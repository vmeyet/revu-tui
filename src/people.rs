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

/// One person as the forge gave them: their handle, and a name that may be empty.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Person<'a> {
    pub(crate) handle: &'a str,
    pub(crate) name: &'a str,
}

impl<'a> From<&'a User> for Person<'a> {
    fn from(user: &'a User) -> Self {
        Self { handle: &user.username, name: &user.name }
    }
}

impl People {
    #[expect(clippy::trivially_copy_pass_by_ref, reason = "serde's skip_serializing_if hands a reference")]
    pub(crate) fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// How `person` reads among `others`, the people of the same thread or list: a first name another of them
    /// shares reads in full, and a person with no name reads as their handle.
    pub(crate) fn name_of<'a>(self, person: Person<'_>, others: impl IntoIterator<Item = Person<'a>>) -> String {
        let name = person.name.trim();
        let shown = match self {
            _ if name.is_empty() => person.handle,
            Self::Handle => person.handle,
            Self::Name => name,
            Self::FirstName if others.into_iter().any(|other| shares_first_name(person, other)) => name,
            Self::FirstName => first_word(name),
        };
        vtui::text::truncate(shown, WIDTH)
    }

    /// `name_of` for a row with little room: a handle reads up to its first `.`, `_` or `-` (`romain.courtois` is
    /// `romain`), the rest being a surname or a company suffix the eye does not need.
    pub(crate) fn short_name_of<'a>(self, person: Person<'_>, others: impl IntoIterator<Item = Person<'a>>) -> String {
        let shown = self.name_of(person, others);
        if shown != person.handle {
            return shown;
        }
        match shown.split(['.', '_', '-']).next() {
            Some(first) if !first.is_empty() => first.to_owned(),
            _ => shown,
        }
    }
}

fn shares_first_name(person: Person<'_>, other: Person<'_>) -> bool {
    !person.handle.eq_ignore_ascii_case(other.handle) && first_word(person.name) == first_word(other.name)
}

fn first_word(name: &str) -> &str {
    name.split_whitespace().next().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const NINA: Person<'static> = Person { handle: "nina", name: "Nina Ramos" };
    const NINA_B: Person<'static> = Person { handle: "ninab", name: "Nina Becker" };
    const OMAR: Person<'static> = Person { handle: "omar", name: "Omar Haddad" };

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
        let unnamed = Person { handle: "build-bot", name: " " };
        assert_eq!(People::Name.name_of(unnamed, []), "build-bot");
        assert_eq!(People::FirstName.name_of(unnamed, [NINA]), "build-bot");
    }

    #[test]
    fn a_long_name_is_cut_with_an_ellipsis() {
        let long = Person { handle: "maria", name: "Maria Fernanda Rodrigues da Silva" };
        let shown = People::Name.name_of(long, []);
        assert_eq!(shown, "Maria Fernanda Rodr…");
    }

    #[test]
    fn a_short_handle_reads_up_to_its_first_separator() {
        let cases = [
            ("romain.courtois", "romain"),
            ("cyrille_enroll", "cyrille"),
            ("adumoulin-enroll", "adumoulin"),
            ("vivien11", "vivien11"),
            ("nina", "nina"),
            ("_hidden", "_hidden"),
            (".dot", ".dot"),
            ("", ""),
        ];
        for (handle, short) in cases {
            assert_eq!(People::Handle.short_name_of(Person { handle, name: "Someone" }, []), short, "{handle}");
        }
    }

    #[test]
    fn a_short_name_keeps_a_name_whole() {
        let hyphenated = Person { handle: "mj.watson", name: "Mary-Jane Watson" };
        assert_eq!(People::FirstName.short_name_of(hyphenated, []), "Mary-Jane");
    }
}
