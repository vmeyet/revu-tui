//! Every project at once, `*`: inside each section, one header per project over its MRs, folded with `zo` and `zc`.
use super::order::{self, ViewChange};
use super::{Action, App, QueueRow};
use crate::diff::fold::{Fold, FoldMove};
use crate::forge::QueueMr;

impl App {
    /// `mrs` under one header per project while the queue shows every project, else as they are. A project comes where
    /// its first MR came, so the newest or most urgent project leads; its MRs keep their order under it.
    pub(super) fn by_project<'m>(&self, section: &'static str, mrs: &[&'m QueueMr]) -> Vec<QueueRow<'m>> {
        if self.scope().is_some() {
            return self.stacked(mrs);
        }
        let mut projects: Vec<(String, Vec<&QueueMr>)> = vec![];
        for &mr in mrs {
            let id = order::project_fold(section, mr);
            match projects.iter_mut().find(|(known, _)| *known == id) {
                Some((_, members)) => members.push(mr),
                None => projects.push((id, vec![mr])),
            }
        }
        let mut rows = vec![];
        for (id, members) in projects {
            let open = !self.queue_view.closed_projects.contains(&id);
            rows.push(QueueRow::Project { id, path: &members[0].project, count: members.len(), open });
            if open {
                rows.extend(self.stacked(&members));
            }
        }
        rows
    }

    /// The project header the cursor sits on or under: its row and its fold.
    fn project_here(&self) -> Option<(usize, String)> {
        let rows = self.queue_rows();
        let here = self.queue_selected.min(rows.len().checked_sub(1)?);
        for (i, row) in rows[..=here].iter().enumerate().rev() {
            match row {
                QueueRow::Project { id, .. } => return Some((i, id.clone())),
                QueueRow::Section { .. } => return None,
                QueueRow::Mr(_) | QueueRow::Stack { .. } | QueueRow::Stacked(_) => {}
            }
        }
        None
    }

    /// `zo`, `zc`, `za` and `enter` on a project: show its MRs or fold them into its header, the cursor on that header.
    /// `None` off a project, and for `zc` on a folded one, so the section folds instead.
    pub(super) fn fold_project(&mut self, fold_move: FoldMove) -> Option<Vec<Action>> {
        let (row, id) = self.project_here()?;
        let now = if self.queue_view.closed_projects.contains(&id) { Fold::Closed } else { Fold::Open };
        let next = fold_move.after(now);
        if now == Fold::Closed && fold_move == FoldMove::Close {
            return None;
        }
        if next == now {
            return Some(vec![]);
        }
        if next == Fold::Closed {
            self.queue_selected = row;
        }
        Some(self.change_view(ViewChange::Project { id, closed: next == Fold::Closed }))
    }
}

#[cfg(test)]
mod tests {
    use crate::tui::app::test_support::*;

    fn headers(app: &App) -> Vec<String> {
        app.queue_rows()
            .iter()
            .filter_map(|row| match row {
                QueueRow::Section { name, .. } => Some((*name).to_owned()),
                QueueRow::Project { path, count, .. } => Some(format!("{path} · {count}")),
                _ => None,
            })
            .collect()
    }

    fn numbers(app: &App) -> Vec<u64> {
        app.queue_rows()
            .iter()
            .filter_map(|row| match row {
                QueueRow::Mr(mr) => Some(mr.number),
                _ => None,
            })
            .collect()
    }

    /// To review holding widgets !42, infra !35 and widgets !43, newest first.
    fn interleaved() -> App {
        let mut sections = sections();
        let infra = sections.watching[0].clone();
        let widgets = sections.to_review[0].clone();
        sections.to_review = vec![widgets.clone(), infra, QueueMr { number: 43, ..widgets }];
        sections.watching.clear();
        let mut app = app();
        app.apply(Incoming::Queue { scope: None, me: "nina".into(), sections, opened: HashMap::new(), cached: false });
        app
    }

    #[test]
    fn every_project_groups_a_section_under_one_header_per_project_in_the_order_of_its_first_mr() {
        let app = interleaved();
        assert_eq!(headers(&app)[..3], ["TO REVIEW", "acme/widgets · 2", "acme/infra · 1"].map(str::to_owned));
        assert_eq!(numbers(&app)[..3], [42, 43, 35]);
    }

    #[test]
    fn the_queue_of_one_project_has_no_project_header() {
        let mut app = scoped_app();
        app.apply(queue_answer(Some("acme/widgets"), scoped_sections(), false));
        assert!(!app.queue_rows().iter().any(|row| matches!(row, QueueRow::Project { .. })));
    }

    #[test]
    fn zc_on_an_mr_folds_its_project_and_the_cursor_lands_on_the_header() {
        let mut app = with_queue();
        let actions = press(&mut app, "zc");
        let [Action::ChangeQueueView { change, .. }] = actions.as_slice() else { panic!("{actions:?}") };
        assert_eq!(change, &ViewChange::Project { id: "TO REVIEW acme/widgets".into(), closed: true });
        assert!(matches!(app.queue_rows()[app.queue_selected], QueueRow::Project { open: false, .. }));
    }

    #[test]
    fn zc_on_a_folded_project_folds_its_section() {
        let mut app = with_queue();
        press(&mut app, "zczc");
        assert!(app.queue_view.closed_sections.contains("TO REVIEW"));
    }

    #[test]
    fn enter_on_a_folded_project_opens_it() {
        let mut app = with_queue();
        press(&mut app, "zc");
        app.handle_key(code(KeyCode::Enter));
        assert!(app.queue_view.closed_projects.is_empty());
    }

    #[test]
    fn zo_on_an_mr_of_an_open_project_leaves_the_cursor_and_saves_nothing() {
        let mut app = interleaved();
        press(&mut app, "j");
        assert_eq!(press(&mut app, "zo"), vec![]);
        assert_eq!(app.selected_mr().map(|mr| mr.number), Some(43));
    }

    #[test]
    fn a_folded_project_comes_back_folded() {
        let mut app = with_queue();
        let change = ViewChange::Project { id: "WATCHING acme/infra".into(), closed: true };
        app.apply(Incoming::QueueView { scope: None, view: change.apply(QueueView::default()) });
        assert!(app.queue_rows().iter().any(|row| matches!(row, QueueRow::Project { open: false, count: 1, .. })));
    }

    #[test]
    fn two_hosts_projects_of_one_path_get_a_header_each() {
        let mut sections = sections();
        let widgets = sections.to_review[0].clone();
        sections.to_review = vec![widgets.clone(), QueueMr { host: crate::forge::Where::Other("github.com".into()), number: 7, ..widgets }];
        let mut app = app();
        app.apply(Incoming::Queue { scope: None, me: "nina".into(), sections, opened: HashMap::new(), cached: false });
        assert_eq!(headers(&app)[..3], ["TO REVIEW", "acme/widgets · 1", "acme/widgets · 1"].map(str::to_owned));
    }
}
