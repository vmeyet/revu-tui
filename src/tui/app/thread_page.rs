//! The thread pane as a page of its own: its title names the MR no diff shows.
use super::test_support::*;

fn first_row(app: &mut App, width: u16) -> String {
    render(app, width, 20).lines().next().unwrap_or_default().to_owned()
}

#[test]
fn below_120_columns_the_title_of_the_thread_page_starts_with_the_mr_number() {
    let mut app = on_the_mr_thread();
    let title = first_row(&mut app, 100);
    assert!(title.starts_with("╭ !42 · on the MR · 1 thread ─"), "{title}");
    assert!(!app.areas.both_shown());
}

#[test]
fn on_github_the_title_of_the_thread_page_names_the_pull_request_with_a_hash() {
    let mut app = on_the_mr_thread();
    app.hosts = crate::forge::Hosts::one("github.com", Kind::GitHub);
    let title = first_row(&mut app, 100);
    assert!(title.starts_with("╭ #42 · on the MR · 1 thread ─"), "{title}");
}

#[test]
fn beside_the_diff_the_title_of_the_thread_pane_has_no_mr_number() {
    let mut app = on_the_mr_thread();
    let title = first_row(&mut app, 130);
    assert!(app.areas.both_shown());
    assert!(title.contains("╭ on the MR · 1 thread ─"), "{title}");
}

#[test]
fn in_revu_local_the_title_of_the_thread_page_has_no_number() {
    let mut app = local_app();
    app.apply(Incoming::Discussions { key: local_key(), discussions: discussions() });
    press(&mut app, "T");
    assert_eq!((listed_place(&app), app.focus), (Some(Place::All), Focus::Side));
    let title = first_row(&mut app, 100);
    assert!(title.starts_with("╭ the whole MR · 3 threads ─"), "{title}");
}

#[test]
fn snapshot_a_thread_page_too_narrow_for_its_title_keeps_the_mr_number() {
    let mut app = with_review();
    press(&mut app, "Tm");
    insta::assert_snapshot!("thread_page_cut", render(&mut app, 30, 8));
}
