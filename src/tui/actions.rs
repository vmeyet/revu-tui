//! The action runner: each action the app asks for runs in its own task and answers through `Incoming`.
use super::app::{self, Action, Failure, Incoming, Post};
use super::backend::{Backend, MrState, OverviewWriter, PlanReader, read_cache, run_blocking};
use crate::ai::typesafe::Unavailable;
use crate::blocking;
use crate::cache::Cache;
use crate::forge::{Forge, MrKey, Sections};
use crate::log::{OrWarn as _, without_output};
use anyhow::{Context as _, Result};
use tokio::sync::mpsc;

/// Sends the reading progress of the MRs `sections` shows, which counts files by their size, and hands `sections` back.
async fn send_progress(backend: &Backend, sections: Sections, send: &impl Fn(Incoming)) -> Option<Sections> {
    let (progress, sections) = run_blocking(&backend.saves, move |saves| (saves.progress(&sections), sections)).await.ok()?;
    send(Incoming::Progress(progress));
    Some(sections)
}

/// In a task of its own: a slow git never holds a queue back.
async fn send_plans(plans: PlanReader, tx: mpsc::UnboundedSender<Incoming>) {
    let read = plans.read().await.map_or(Incoming::NoPlans, |plans| Incoming::Plans(Box::new(plans)));
    if tx.send(read).is_err() {
        tracing::debug!("the plans landed after the loop ended");
    }
}

/// Every action runs in its own task and answers through `Incoming`; the loop never awaits the network.
pub(super) fn spawn(action: Action, backend: &Backend, tx: mpsc::UnboundedSender<Incoming>) {
    let backend = backend.clone();
    tokio::spawn(async move {
        let send_unlogged = |incoming: Incoming| {
            #[expect(clippy::let_underscore_must_use, reason = "the loop drops its receiver only when revu quits or switches space")]
            let _ = tx.send(incoming);
        };
        let send = |incoming: Incoming| {
            log_failure(&incoming);
            send_unlogged(incoming);
        };
        let send_from_agent = |what: Failure, outcome: Result<Incoming>| match outcome {
            Ok(incoming) => send(incoming),
            Err(e) => {
                tracing::warn!("{what:?} failed: {}", without_output(&e));
                send_unlogged(Incoming::Failed { what, message: crate::sanitize::text(&format!("{e:#}")).into_owned() });
            }
        };
        match action {
            Action::LoadQueue { scope, from_cache } => {
                if from_cache {
                    let wanted = scope.clone();
                    if let Some(view) = read_cache(&backend.saves, move |saves| saves.queue_view(wanted.as_ref())).await {
                        send(Incoming::QueueView { scope: scope.clone(), view });
                    }
                    let wanted = scope.clone();
                    let pins = read_cache(&backend.saves, move |saves| saves.pins(wanted.as_ref())).await;
                    send(Incoming::Pins { scope: scope.clone(), pins });
                    send(Incoming::Overviews(read_cache(&backend.overviews, OverviewWriter::kept).await));
                    let wanted = scope.clone();
                    let memory =
                        read_cache(&backend.homes, move |homes| crate::track_store::read(&homes.cache, &homes.others, wanted.as_ref()))
                            .await;
                    send(Incoming::TrackMemory { scope: scope.clone(), memory: Box::new(memory) });
                }
                let wanted = scope.clone();
                if let Some(cached) = read_cache(&backend.queues, move |queues| queues.cached(wanted)).await.filter(|_| from_cache) {
                    send(cached);
                }
                tokio::spawn(send_plans(backend.plans.clone(), tx.clone()));
                match backend.queues.load(scope).await {
                    Ok((answer, follow)) => {
                        let shown = match &answer {
                            Incoming::Queue { sections, .. } => Some(sections.clone()),
                            _ => None,
                        };
                        send(answer);
                        let awaiting = shown.as_ref().map(Sections::awaiting_sizes).unwrap_or_default();
                        let shown = match shown {
                            Some(sections) => send_progress(&backend, sections, &send).await,
                            None => None,
                        };
                        follow.into_iter().for_each(send);
                        let counted = backend.queues.count_sizes(awaiting, &send).await;
                        if let Some(sections) = shown.filter(|_| !counted.is_empty()) {
                            send_progress(&backend, sections.with_sizes(&counted), &send).await;
                        }
                    }
                    Err(e) => send(failed(Failure::Queue, &e)),
                }
            }
            Action::ChangeQueueView { scope, change, order } => {
                let saved = run_blocking(&backend.saves, move |saves| saves.change_queue_view(scope.as_ref(), change, order)).await;
                if let Err(e) = saved.and_then(|written| written) {
                    send(failed(Failure::Local, &e));
                }
            }
            Action::MarkMentionsDone { key, ids } => {
                if let Err(e) = backend.homes.with_forge(&key, async |forge| forge.mark_done(&ids).await).await {
                    send(failed(Failure::Mention, &e));
                }
            }
            Action::ChangePin { scope, key, change, order } => {
                let saved = run_blocking(&backend.saves, move |saves| saves.change_pin(scope.as_ref(), &key, change, order)).await;
                if let Err(e) = saved.and_then(|written| written) {
                    send(failed(Failure::Local, &e));
                }
            }
            Action::AskUnlisted { scope, unlisted, ask } => {
                let found = backend.homes.track_asker().ask(scope.as_ref(), unlisted).await;
                send(Incoming::Unlisted { scope, ask, found });
            }
            Action::RememberTracks { scope, sighting } => {
                let saved =
                    run_blocking(&backend.homes, move |homes| crate::track_store::save(&homes.cache, scope.as_ref(), &sighting)).await;
                if let Err(e) = saved.and_then(|written| written) {
                    send(failed(Failure::Local, &e));
                }
            }
            Action::WriteOverview(track) => {
                let id = track.id.clone();
                let overview = backend.overviews.write(*track).await;
                send(Incoming::Overview { track: id, overview: overview.map(Box::new) });
            }
            Action::EditTrack { scope, edit, order } => {
                let saved = run_blocking(&backend.saves, move |saves| saves.edit_track(scope.as_ref(), &edit, order)).await;
                if let Err(e) = saved.and_then(|written| written) {
                    send(failed(Failure::Local, &e));
                }
            }
            Action::Open(key) => {
                let _opening = backend.reviews.start_opening();
                let wanted = key.clone();
                let cached = read_cache(&backend.reviews, move |reviews| reviews.open_cached(&wanted)).await;
                let painted = cached.as_ref().and_then(painted_head);
                if let Some(cached) = cached {
                    send(cached);
                    backend.reviews.resume(&key, &send).await;
                }
                let fresh = match &painted {
                    Some(head) => backend.reviews.reopen(key.clone(), head).await,
                    None => backend.reviews.open_fresh(key.clone()).await,
                };
                let arrived = fresh.is_ok();
                send(fresh.unwrap_or_else(|e| failed(Failure::Open { key: key.clone() }, &backend.with_host_hint(&key, e))));
                if arrived && painted.is_none() {
                    backend.reviews.resume(&key, &send).await;
                }
            }
            Action::Prefetch(plan) => {
                futures_util::future::join_all(plan.into_iter().map(|ahead| backend.reviews.load_ahead(ahead))).await;
            }
            Action::RefreshMr(key) => {
                send(backend.reviews.fetch_review(key.clone()).await.unwrap_or_else(|e| failed(Failure::Poll { key }, &e)));
            }
            Action::PollMr { key, head } => {
                send(backend.reviews.poll_review(key.clone(), &head).await.unwrap_or_else(|e| failed(Failure::Poll { key }, &e)));
            }
            Action::RefreshDiscussions(key) => {
                send(backend.reviews.fetch_discussions(key.clone()).await.unwrap_or_else(|e| failed(Failure::Poll { key }, &e)));
            }
            Action::SaveState { key, order, fold, viewed, auto_folded, side_by_side, spot } => {
                let auto_folded = (*auto_folded).clone();
                let chosen = MrState { fold, viewed_files: viewed, auto_folded, side_by_side, spot, ..MrState::default() };
                let save = run_blocking(&backend.saves, move |saves| saves.save_state(&key, order, chosen));
                if let Err(e) = save.await.and_then(|saved| saved) {
                    send(failed(Failure::Local, &e));
                }
            }
            Action::MarkAgentRead { key, at } => {
                if let Err(e) = run_blocking(&backend.saves, move |saves| saves.mark_agent_read(&key, at)).await {
                    tracing::warn!("marking the agent of the MR read failed: {e:#}");
                }
            }
            Action::Notify { title, body } => {
                if let Err(e) = notify(&backend.notifier, &title, &body).await {
                    send(failed(Failure::Local, &e));
                }
            }
            Action::OpenUrl(url) => {
                send(
                    crate::desktop::open_url(&url)
                        .await
                        .map_or_else(|e| failed(Failure::Local, &e), |()| Incoming::Done("opened in the browser".into())),
                );
            }
            Action::SaveTheme(name) => {
                if let Err(e) = blocking::run(move || save_theme(&name)).await {
                    send(failed(Failure::Local, &e));
                }
            }
            Action::SaveCoverage(shows) => {
                if let Err(e) = blocking::run(move || save_coverage(shows)).await {
                    send(failed(Failure::Local, &e));
                }
            }
            Action::Share { target, message, done } => {
                send(crate::share::send(&target, &message).await.map_or_else(|e| failed(Failure::Local, &e), |()| Incoming::Done(done)));
            }
            Action::RememberShare { host, target } => {
                blocking::run(move || crate::share::remember(&Cache::shared(), &host, target.as_deref()))
                    .await
                    .or_warn("remembering the share target");
            }
            Action::RememberMe { host, username } => {
                blocking::run(move || crate::config::Config::correct_username(&host, &username))
                    .await
                    .or_warn("saving my corrected username");
            }
            Action::Copy { text, done } => {
                let copied = match &backend.clipboard {
                    Some(clipboard) => clipboard.write(&text).await,
                    None => Ok(()),
                };
                send(copied.map_or_else(|e| failed(Failure::Local, &e), |()| Incoming::Done(done)));
            }
            Action::SaveDraft { key, draft } => send(match backend.drafts.save(key.clone(), draft).await {
                Ok(saved) => saved,
                Err(e) => failed(Failure::Draft { key }, &e),
            }),
            Action::UpdateDraft { key, id, draft, held } => send(match backend.drafts.update(&key, id, &draft).await {
                Ok(()) => Incoming::DraftChanged { key },
                Err(e) => failed(Failure::DraftUpdate { key, held, wanted: draft.body }, &e),
            }),
            Action::DeleteDraft { key, id, held } => send(match backend.drafts.delete(&key, id).await {
                Ok(()) => Incoming::DraftChanged { key },
                Err(e) => failed(Failure::DraftDelete { key, held }, &e),
            }),
            Action::Publish { key, kind, count } => {
                send(backend.drafts.publish(key.clone(), kind, count).await.unwrap_or_else(|e| failed(Failure::Publish { key }, &e)));
            }
            Action::Post { key, to, body } => {
                send(match backend.homes.with_forge(&key, async |forge| post(forge, &key, &to, &body).await).await {
                    Ok(()) => Incoming::Posted { key, to },
                    Err(e) => failed(Failure::Post { key, to }, &e),
                });
            }
            Action::EditNote { key, thread, note, body } => {
                send(match backend.homes.with_forge(&key, async |forge| forge.edit_note(&key, &note, &body).await).await {
                    Ok(body) => Incoming::NoteEdited { key, thread, note, body },
                    Err(e) => failed(Failure::EditNote { key, thread, note }, &e),
                });
            }
            Action::DeleteNote { key, thread, note } => {
                let outcome = backend.homes.with_forge(&key, async |forge| forge.delete_note(&key, &note).await).await;
                send(match outcome {
                    Ok(()) => Incoming::NoteDeleted { key, thread, note: note.id },
                    Err(e) => failed(Failure::DeleteNote { key }, &e),
                });
            }
            Action::Resolve { key, thread, resolved } => {
                send(match backend.homes.with_forge(&key, async |forge| forge.resolve(&key, &thread, resolved).await).await {
                    Ok(()) => Incoming::Resolved { key, thread, resolved },
                    Err(e) => failed(Failure::Resolve { key, thread, resolved }, &e),
                });
            }
            Action::LoadFile { key, path, sha } => {
                let outcome = backend.homes.with_forge(&key, async |forge| forge.file(&key, &path, &sha).await).await;
                send(outcome.map_or_else(|e| failed(Failure::Local, &e), |text| Incoming::File { key, path, sha, text }));
            }
            Action::React { key, thread, index, note, emoji, change } => {
                if let Err(e) = backend.homes.with_forge(&key, async |forge| forge.react(&note, emoji, change).await).await {
                    send(failed(app::react_failure(thread, index, emoji, change), &e));
                }
            }
            Action::CountReaction { host, emoji } => {
                blocking::run(move || crate::reactions::record(&Cache::shared(), &host, emoji)).await.or_warn("counting the reaction");
            }
            Action::ReadToMerge { key, read } => {
                let outcome = backend.homes.with_forge(&key, async |forge| forge.mr(&key).await).await;
                send(match outcome {
                    Ok(mr) => Incoming::MrToMerge { key, read, mr: Box::new(mr) },
                    Err(e) => failed(Failure::ReadToMerge { read }, &e),
                });
            }
            Action::Merge { key, head, plan } => {
                let outcome = backend.homes.with_forge(&key, async |forge| forge.merge(&key, &head, plan).await).await;
                send(outcome.map_or_else(|e| failed(Failure::Merge, &e), |()| Incoming::Merged { key }));
            }
            Action::AutoMerge { key, change } => {
                let outcome = backend.homes.with_forge(&key, async |forge| forge.auto_merge(&key, &change).await).await;
                send(match outcome {
                    Ok(()) => Incoming::AutoMergeChanged { key, change },
                    Err(e) => failed(Failure::AutoMerge { key }, &e),
                });
            }
            Action::SetReadiness { key, readiness } => {
                let outcome = backend.homes.with_forge(&key, async |forge| forge.set_readiness(&key, readiness).await).await;
                send(match outcome {
                    Ok(()) => Incoming::ReadinessSet { key, readiness },
                    Err(e) => failed(Failure::SetReadiness { key }, &e),
                });
            }
            Action::SetTitle { key, title, readiness } => {
                let outcome = backend.homes.with_forge(&key, async |forge| forge.set_title(&key, &title, readiness).await).await;
                send(match outcome {
                    Ok(()) => Incoming::TitleSet { key },
                    Err(e) => failed(Failure::SetTitle { key }, &e),
                });
            }
            Action::Apply { key, branch, suggestion } => {
                let outcome = backend.homes.with_forge(&key, async |forge| forge.apply(&key, &branch, &suggestion).await).await;
                send(match outcome {
                    Ok(()) => Incoming::Applied { key, branch },
                    Err(e) => failed(Failure::Apply { key }, &e),
                });
            }
            Action::LoadImage { key, url, bounds } => {
                let image = backend.files.image(&key, &url, bounds).await;
                send(Incoming::Image { url, image });
            }
            Action::LoadChecks { key, head } => {
                let outcome = backend.homes.with_forge(&key, async |forge| forge.checks(&key, &head).await).await;
                send(match outcome {
                    Ok(checks) => Incoming::Checks { key, checks },
                    Err(e) => failed(Failure::Checks { key }, &e),
                });
            }
            Action::LoadCoverage { key, refs } => {
                let outcome = backend.reviews.coverage(&key, &refs).await;
                let head = refs.head;
                send(match outcome {
                    Ok(coverage) => Incoming::Coverage { key, head, coverage },
                    Err(e) => failed(Failure::Coverage { key, head }, &e),
                });
            }
            Action::LoadCommits { key, head } => {
                let outcome = backend.homes.with_forge(&key, async |forge| forge.commits(&key).await).await;
                send(match outcome {
                    Ok(commits) => Incoming::Commits { key, head, commits },
                    Err(e) => failed(Failure::Commits { key, head }, &e),
                });
            }
            Action::LoadCommitDiff { key, commit, at } => {
                let outcome = backend.reviews.commit_diff(&key, &commit.sha, *at).await;
                send(match outcome {
                    Ok(review) => Incoming::CommitDiff { key, commit, review: Box::new(review) },
                    Err(e) => failed(Failure::CommitDiff { key, sha: commit.sha }, &e),
                });
            }
            Action::LoadProse { key, base, head, sides } => {
                let outcome = backend.files.prose(&key, &base, &head, &sides).await;
                send(match outcome {
                    Ok(versions) => Incoming::Prose { key, base, head, sides, versions: versions.into() },
                    Err(e) => failed(Failure::Prose { key, base, head, sides }, &e),
                });
            }
            Action::LoadDeployments { key, branch, head } => {
                if let Ok(deployments) = backend.homes.with_forge(&key, async |forge| forge.deployments(&key, &branch, &head).await).await {
                    send(Incoming::Deployments { key, deployments });
                }
            }
            Action::Approve { key, change } => {
                let outcome = backend.homes.with_forge(&key, async |forge| forge.approve(&key, change).await).await;
                send(match outcome {
                    Ok(()) => Incoming::Approved { key, change },
                    Err(e) => failed(Failure::Approve { key }, &e),
                });
            }
            Action::View { key, path, sha, line, note } => {
                let outcome = backend.files.view(key, &path, &sha, line, note).await;
                send(outcome.unwrap_or_else(|e| Incoming::Failed { what: Failure::Local, message: format!("{e:#}") }));
            }
            Action::Triage(mr) => {
                let failed = |e: Unavailable| Incoming::Failed { what: Failure::Triage { row: Some(mr.key()) }, message: e.notice() };
                send(backend.ai.triage(&mr).await.unwrap_or_else(failed));
            }
            Action::ReadStepScores(wanted) => {
                send(Incoming::StepsScored { asked: vec![], scored: backend.ai.read_step_scores(wanted).await });
            }
            Action::ScoreSteps(wanted) => send(Incoming::StepsScored {
                asked: wanted.iter().map(|wanted| wanted.mr.clone()).collect(),
                scored: backend.ai.score_steps(&wanted).await,
            }),
            Action::Read { key, head, waits, files } => {
                send(
                    backend
                        .ai
                        .read(key, head, waits, files)
                        .await
                        .unwrap_or_else(|e| Incoming::Failed { what: Failure::Triage { row: None }, message: e.notice() }),
                );
            }
            Action::Session { subject, choice } => send_from_agent(Failure::Local, backend.session(*subject, choice).await),
            Action::WatchSessions(subjects) => match backend.watch_sessions(subjects).await {
                Ok(listing) => send(Incoming::Sessions(listing)),
                Err(e) => tracing::warn!("reading the agent sessions failed, the last ones stay: {}", without_output(&e)),
            },
            Action::QuickReview(mr) => {
                let key = mr.key.clone();
                send_from_agent(Failure::QuickReview { key }, backend.quick_review(*mr).await);
            }
            Action::SendDrafts { branch, message, drafts } => {
                send_from_agent(Failure::Send, backend.send_drafts(*branch, message, drafts).await);
            }
            Action::ChangeLocal { key, change } => {
                send(backend.reviews.change_local(key, change).await.unwrap_or_else(|e| failed(Failure::Local, &e)));
            }
            Action::FindOtherSpace => {
                let rows = match &backend.other_space {
                    Some(other) => other.rows().await,
                    None => None,
                };
                send(Incoming::OtherSpace(rows));
            }
            Action::FindFinished(ask) => {
                let answer = backend.homes.find_finished(&ask).await;
                send(Incoming::FinishedFound { ask, answer });
            }
            Action::Compose { .. } => unreachable!("the loop runs the editor itself"),
        }
    });
}

/// `:set theme=`: read back on the next start, as what `:set coverage=` saves is.
fn save_theme(name: &str) -> Result<()> {
    let mut config = crate::config::Config::load()?;
    config.tui.theme = Some(name.to_owned());
    config.save()
}

fn save_coverage(shows: bool) -> Result<()> {
    let mut config = crate::config::Config::load()?;
    config.review.coverage = shows;
    config.save()
}

/// The head commit of a review painted from the cache.
fn painted_head(cached: &Incoming) -> Option<crate::forge::Sha> {
    match cached {
        Incoming::Review { review, .. } => Some(review.mr.refs.head.clone()),
        _ => None,
    }
}

async fn post(forge: &Forge, key: &MrKey, to: &Post, body: &str) -> Result<()> {
    match to {
        Post::Thread(position) => forge.comment(key, body, Some(position)).await.map(|_| ()),
        Post::Reply(thread) => forge.reply(key, thread, body).await,
    }
}

fn log_failure(incoming: &Incoming) {
    if let Incoming::Failed { what, message } = incoming {
        tracing::warn!("{what:?} failed: {message}");
    }
}

pub(super) fn failed(what: Failure, err: &anyhow::Error) -> Incoming {
    Incoming::Failed { what, message: err.to_string() }
}

async fn notify(notifier: &crate::notify::Notifier, title: &str, body: &str) -> Result<()> {
    let output = notifier.command(title, body).stdin(std::process::Stdio::null()).output().await.context("running the notifier")?;
    anyhow::ensure!(output.status.success(), "the notifier failed: {}", String::from_utf8_lossy(&output.stderr).trim());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Never polled, so nothing runs: the types alone prove the helpers wait without blocking a runtime thread.
    #[test]
    fn the_notifier_is_a_future_so_it_never_blocks_the_runtime() {
        fn future<F: Future<Output = Result<()>>>(_: F) {}
        future(notify(&crate::notify::Notifier::default(), "title", "body"));
    }
}
