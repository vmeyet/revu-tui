//! How a person reads where revu shows who wrote, approved or reviews something, as `[display] people` says.
//! Where the reader acts, typing, copying or sending to the forge, the handle stays: it is all the forge knows.
use crate::forge::User;
use serde::{Deserialize, Serialize};

/// A name longer than this is cut, so what follows it on the row still shows.
const WIDTH: usize = 20;

/// `[display] people`: a person by their handle, their full name, or their first name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum People {
    #[default]
    Handle,
    Name,
    FirstName,
}

/// One person as the forge gave them: their username, and a name that may be empty.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Person<'a> {
    pub(crate) username: &'a str,
    pub(crate) name: &'a str,
}

impl<'a> From<&'a User> for Person<'a> {
    fn from(user: &'a User) -> Self {
        Self { username: &user.username, name: &user.name }
    }
}

impl People {
    #[expect(clippy::trivially_copy_pass_by_ref, reason = "serde's skip_serializing_if hands a reference")]
    pub(crate) fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// How `person` reads among `others`, the people of the same thread or list: a first name another of them
    /// shares reads in full, a long name is cut, and a person with no name reads as their whole username.
    pub(crate) fn name_of<'a>(self, person: Person<'_>, others: impl IntoIterator<Item = Person<'a>>) -> String {
        match self.name_to_show(person, others) {
            Some(name) => vtui::text::truncate(name, WIDTH),
            None => person.username.to_owned(),
        }
    }

    /// `name_of` for a row with little room: a username reads up to its first `.`, `_` or `-` (`zephyr.quill` is
    /// `zephyr`), the rest being a surname or a company suffix the eye does not need.
    pub(crate) fn short_name_of<'a>(self, person: Person<'_>, others: impl IntoIterator<Item = Person<'a>>) -> String {
        match self.name_to_show(person, others) {
            Some(name) => vtui::text::truncate(name, WIDTH),
            None => short_username(person.username).to_owned(),
        }
    }

    /// The name `person` reads as, `None` for their username: under `handle`, or when the forge gave no name of its
    /// own (GitHub fills an empty one with the login).
    fn name_to_show<'p, 'a>(self, person: Person<'p>, others: impl IntoIterator<Item = Person<'a>>) -> Option<&'p str> {
        let name = person.name.trim();
        match self {
            _ if name.is_empty() || name == person.username => None,
            Self::Handle => None,
            Self::Name => Some(name),
            Self::FirstName if others.into_iter().any(|other| shares_first_name(person, other)) => Some(name),
            Self::FirstName => Some(first_word(name)),
        }
    }
}

fn short_username(username: &str) -> &str {
    match username.split(['.', '_', '-']).next() {
        Some(first) if !first.is_empty() => first,
        _ => username,
    }
}

fn shares_first_name(person: Person<'_>, other: Person<'_>) -> bool {
    let first = |person: Person<'_>| first_word(person.name).to_lowercase();
    !person.username.eq_ignore_ascii_case(other.username) && first(person) == first(other)
}

fn first_word(name: &str) -> &str {
    name.split_whitespace().next().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const NINA: Person<'static> = Person { username: "nina", name: "Nina Ramos" };
    const NINA_B: Person<'static> = Person { username: "ninab", name: "Nina Becker" };
    const OMAR: Person<'static> = Person { username: "omar", name: "Omar Haddad" };

    #[test]
    fn the_default_shows_the_handle() {
        assert_eq!(People::default().name_of(NINA, [OMAR]), "nina");
    }

    #[test]
    fn name_shows_the_full_name() {
        assert_eq!(People::Name.name_of(NINA, [OMAR]), "Nina Ramos");
    }

    #[test]
    fn first_name_shows_the_first_word_of_the_name() {
        assert_eq!(People::FirstName.name_of(NINA, [NINA, OMAR]), "Nina");
    }

    #[test]
    fn first_name_shows_the_full_name_when_another_person_shares_the_first_name() {
        assert_eq!(People::FirstName.name_of(NINA, [NINA, NINA_B]), "Nina Ramos");
        assert_eq!(People::FirstName.name_of(NINA_B, [NINA, NINA_B]), "Nina Becker");
    }

    #[test]
    fn a_person_with_no_name_shows_the_handle() {
        let unnamed = Person { username: "build-bot", name: " " };
        assert_eq!(People::Name.name_of(unnamed, []), "build-bot");
        assert_eq!(People::FirstName.name_of(unnamed, [NINA]), "build-bot");
    }

    #[test]
    fn a_long_name_is_cut_with_an_ellipsis() {
        let long = Person { username: "maria", name: "Maria Fernanda Rodrigues da Silva" };
        let shown = People::Name.name_of(long, []);
        assert_eq!(shown, "Maria Fernanda Rodr…");
    }

    #[test]
    fn a_short_handle_reads_up_to_its_first_separator() {
        let cases = [
            ("zephyr.quill", "zephyr"),
            ("mango_otter", "mango"),
            ("turnip-acme", "turnip"),
            ("gizmo42", "gizmo42"),
            ("nina", "nina"),
            ("_hidden", "_hidden"),
            (".dot", ".dot"),
            ("", ""),
        ];
        for (handle, short) in cases {
            assert_eq!(People::Handle.short_name_of(Person { username: handle, name: "Someone" }, []), short, "{handle}");
        }
    }

    #[test]
    fn a_long_username_is_never_cut() {
        let long = Person { username: "bartholomew.pumpernickel-acme", name: "Bartholomew Pumpernickel" };
        assert_eq!(People::Handle.name_of(long, []), "bartholomew.pumpernickel-acme");
        assert_eq!(People::Handle.short_name_of(long, []), "bartholomew");
    }

    #[test]
    fn a_name_the_forge_filled_with_the_username_reads_as_the_username() {
        let login = Person { username: "bartholomew.pumpernickel-acme", name: "bartholomew.pumpernickel-acme" };
        assert_eq!(People::Name.short_name_of(login, []), "bartholomew");
    }

    #[test]
    fn a_person_listed_twice_does_not_clash_with_themself() {
        let shouting = Person { username: "NINA", name: "nina ramos" };
        assert_eq!(People::FirstName.name_of(NINA, [NINA, shouting]), "Nina");
    }

    #[test]
    fn first_names_clash_whatever_their_case() {
        let lower = Person { username: "nina-b", name: "nina becker" };
        assert_eq!(People::FirstName.name_of(NINA, [lower]), "Nina Ramos");
    }

    #[test]
    fn a_short_name_keeps_a_name_whole() {
        let hyphenated = Person { username: "mj.watson", name: "Mary-Jane Watson" };
        assert_eq!(People::FirstName.short_name_of(hyphenated, []), "Mary-Jane");
    }
}
