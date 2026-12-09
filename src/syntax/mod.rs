//! Syntax colours for diff lines, from tree-sitter grammars.
//!
//! Adding a language is one grammar crate in `Cargo.toml` and one entry in [`LANGUAGES`]:
//! its name, the file extensions it claims, and a function building its highlight configuration.
//! Grammars load on first use only, so startup never pays for a language no open file needs.
use std::ops::Range;
use std::sync::OnceLock;
use tree_sitter_highlight::{HighlightConfiguration, HighlightEvent, Highlighter};

pub(crate) use vtui::theme::Token;

/// The coloured byte ranges of one line of text.
pub(crate) type Spans = Vec<(Range<usize>, Token)>;

/// One language the diff can colour.
pub(crate) struct Language {
    pub(crate) name: &'static str,
    /// Lower-case file extensions, without the dot.
    pub(crate) extensions: &'static [&'static str],
    config: fn() -> Option<HighlightConfiguration>,
    /// `None` inside when the grammar's query does not build: the language then stays uncoloured.
    loaded: OnceLock<Option<HighlightConfiguration>>,
}

impl Language {
    const fn new(name: &'static str, extensions: &'static [&'static str], config: fn() -> Option<HighlightConfiguration>) -> Self {
        Self { name, extensions, config, loaded: OnceLock::new() }
    }

    /// The configuration, built the first time a file of this language is highlighted or [`load`]ed.
    fn configuration(&self) -> Option<&HighlightConfiguration> {
        self.loaded
            .get_or_init(|| {
                let mut config = (self.config)()?;
                config.configure(&CAPTURES.map(|(name, _)| name));
                Some(config)
            })
            .as_ref()
    }

    fn claims(&self, extension: &str) -> bool {
        self.extensions.iter().any(|known| known.eq_ignore_ascii_case(extension))
    }
}

/// Every language revu colours. Order matters only when two claim one extension: the first wins.
pub(crate) static LANGUAGES: [Language; 9] = [
    Language::new("TypeScript", &["ts", "mts", "cts"], typescript),
    Language::new("TSX", &["tsx"], tsx),
    Language::new("JavaScript", &["js", "mjs", "cjs", "jsx"], javascript),
    Language::new("Python", &["py", "pyi"], python),
    Language::new("JSON", &["json", "jsonc"], json),
    Language::new("SQL", &["sql"], sql),
    Language::new("Bash", &["sh", "bash", "zsh"], bash),
    Language::new("Terraform", &["tf", "tfvars", "hcl"], hcl),
    Language::new(MARKDOWN, &["md", "markdown"], markdown),
];

/// Emphasis, code spans and links inside a markdown block; only ever reached as an injection.
static MARKDOWN_INLINE: Language = Language::new("Markdown inline", &[], markdown_inline);

const MARKDOWN: &str = "Markdown";

pub(crate) fn is_markdown(path: &str) -> bool {
    language_for(path, &LANGUAGES).is_some_and(|language| language.name == MARKDOWN)
}

/// The language of a path, by its extension; nothing is loaded by asking.
pub(crate) fn language_for(path: &str, languages: &'static [Language]) -> Option<&'static Language> {
    let (_, extension) = path.rsplit_once('.')?;
    languages.iter().find(|language| language.claims(extension))
}

/// The language a code fence's tag names, by its name or one of its extensions: `ts`, `python`, `JSON`.
pub(crate) fn language_named(tag: &str, languages: &'static [Language]) -> Option<&'static Language> {
    languages.iter().find(|language| language.name.eq_ignore_ascii_case(tag) || language.claims(tag))
}

/// Builds the grammar of `language` ahead of its first highlight; its query takes a while to compile.
pub(crate) fn load(language: &Language) {
    if language.configuration().is_none() {
        tracing::warn!(language = language.name, "its highlight query does not build");
    }
}

/// The spans of each line of `source`, split on `\n`; one entry per line, empty for uncoloured ones.
/// A grammar that fails to parse leaves every line uncoloured rather than failing the diff.
pub(crate) fn highlight(language: &Language, source: &str) -> Vec<Spans> {
    let starts: Vec<usize> = std::iter::once(0).chain(source.match_indices('\n').map(|(i, _)| i + 1)).collect();
    let mut lines: Vec<Spans> = vec![Vec::new(); starts.len()];
    let Some(config) = language.configuration() else { return lines };
    let mut highlighter = Highlighter::new();
    let Ok(events) = highlighter.highlight(config, source.as_bytes(), None, None, injected) else { return lines };
    let mut stack: Vec<Token> = Vec::new();
    for event in events {
        match event {
            Ok(HighlightEvent::HighlightStart(capture)) => stack.push(CAPTURES[capture.0].1),
            Ok(HighlightEvent::HighlightEnd) => {
                stack.pop();
            }
            Ok(HighlightEvent::Source { start, end }) => {
                if let Some(&token) = stack.last() {
                    push_span(&mut lines, &starts, start..end, token);
                }
            }
            Err(_) => return vec![Vec::new(); starts.len()],
        }
    }
    lines
}

fn injected<'a>(name: &str) -> Option<&'a HighlightConfiguration> {
    (name == "markdown_inline").then(|| MARKDOWN_INLINE.configuration()).flatten()
}

/// Splits a source range across the lines it spans, as byte ranges within each line.
fn push_span(lines: &mut [Spans], starts: &[usize], range: Range<usize>, token: Token) {
    let first = starts.partition_point(|&s| s <= range.start).saturating_sub(1);
    for (index, &line_start) in starts.iter().enumerate().skip(first) {
        if line_start >= range.end {
            break;
        }
        let line_end = starts.get(index + 1).map_or(usize::MAX, |next| next - 1);
        let start = range.start.max(line_start);
        let end = range.end.min(line_end);
        if start < end {
            lines[index].push((start - line_start..end - line_start, token));
        }
    }
}

/// The capture names the grammars' queries use, most specific first, and the token each paints.
/// tree-sitter matches a capture to the longest listed name that prefixes it, so `string` also
/// covers `string.special`.
const CAPTURES: [(&str, Token); 27] = [
    ("keyword", Token::Keyword),
    ("conditional", Token::Keyword),
    ("repeat", Token::Keyword),
    ("include", Token::Keyword),
    ("string", Token::String),
    ("escape", Token::String),
    ("comment", Token::Comment),
    ("number", Token::Number),
    ("float", Token::Number),
    ("boolean", Token::Constant),
    ("constant", Token::Constant),
    ("type", Token::Type),
    ("constructor", Token::Type),
    ("attribute", Token::Type),
    ("function", Token::Function),
    ("method", Token::Function),
    ("variable.builtin", Token::Constant),
    ("property", Token::Function),
    ("operator", Token::Punctuation),
    ("punctuation", Token::Punctuation),
    ("tag", Token::Keyword),
    ("text.title", Token::Keyword),
    ("text.literal", Token::String),
    ("text.emphasis", Token::Constant),
    ("text.strong", Token::Constant),
    ("text.reference", Token::Function),
    ("text.uri", Token::Type),
];

fn build(language: tree_sitter::Language, name: &str, highlights: &str, locals: &str) -> Option<HighlightConfiguration> {
    HighlightConfiguration::new(language, name, highlights, "", locals).ok()
}

fn typescript() -> Option<HighlightConfiguration> {
    let highlights = format!("{}\n{}", tree_sitter_typescript::HIGHLIGHTS_QUERY, tree_sitter_javascript::HIGHLIGHT_QUERY);
    let locals = format!("{}\n{}", tree_sitter_typescript::LOCALS_QUERY, tree_sitter_javascript::LOCALS_QUERY);
    build(tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(), "typescript", &highlights, &locals)
}

fn tsx() -> Option<HighlightConfiguration> {
    let highlights = format!(
        "{}\n{}\n{}",
        tree_sitter_typescript::HIGHLIGHTS_QUERY,
        tree_sitter_javascript::JSX_HIGHLIGHT_QUERY,
        tree_sitter_javascript::HIGHLIGHT_QUERY
    );
    let locals = format!("{}\n{}", tree_sitter_typescript::LOCALS_QUERY, tree_sitter_javascript::LOCALS_QUERY);
    build(tree_sitter_typescript::LANGUAGE_TSX.into(), "tsx", &highlights, &locals)
}

fn javascript() -> Option<HighlightConfiguration> {
    let highlights = format!("{}\n{}", tree_sitter_javascript::JSX_HIGHLIGHT_QUERY, tree_sitter_javascript::HIGHLIGHT_QUERY);
    build(tree_sitter_javascript::LANGUAGE.into(), "javascript", &highlights, tree_sitter_javascript::LOCALS_QUERY)
}

fn python() -> Option<HighlightConfiguration> {
    build(tree_sitter_python::LANGUAGE.into(), "python", tree_sitter_python::HIGHLIGHTS_QUERY, "")
}

fn json() -> Option<HighlightConfiguration> {
    build(tree_sitter_json::LANGUAGE.into(), "json", tree_sitter_json::HIGHLIGHTS_QUERY, "")
}

/// The grammar's query is written for Neovim: its number patterns use Lua's `%d`, which the Rust
/// highlighter reads as a literal `%`, so every literal stayed a string; comments also carry a
/// Neovim-only `@spell`. Here a literal is a string only when quoted, a number when it is digits.
fn sql() -> Option<HighlightConfiguration> {
    const LITERALS: &str = r#"((literal) @string (#match? @string "^['\"]"))
((literal) @number (#match? @number "^[-+]?[0-9]*[.]?[0-9]+$"))
"#;
    let upstream = tree_sitter_sequel::HIGHLIGHTS_QUERY.replace("@comment @spell", "@comment");
    let kept: Vec<String> = upstream
        .split("\n\n")
        .filter(|block| !block.contains("%d"))
        .map(|block| block.lines().filter(|line| line.trim() != "(literal) @string").collect::<Vec<_>>().join("\n"))
        .collect();
    build(tree_sitter_sequel::LANGUAGE.into(), "sql", &format!("{LITERALS}{}", kept.join("\n\n")), "")
}

fn bash() -> Option<HighlightConfiguration> {
    build(tree_sitter_bash::LANGUAGE.into(), "bash", tree_sitter_bash::HIGHLIGHT_QUERY, "")
}

/// The grammar crate ships no highlight query, so this one is written here.
fn hcl() -> Option<HighlightConfiguration> {
    const HIGHLIGHTS: &str = r#"(comment) @comment
(block (identifier) @keyword)
(attribute (identifier) @property)
(object_elem key: (expression (variable_expr (identifier) @property)))
(function_call (identifier) @function)
(get_attr (identifier) @property)
((variable_expr (identifier) @variable.builtin)
  (#match? @variable.builtin "^(var|local|module|data|path|each|count|self|terraform)$"))
[(string_lit) (quoted_template) (heredoc_template)] @string
(numeric_lit) @number
(bool_lit) @boolean
(null_lit) @constant
["for" "endfor" "in" "if" "else" "endif"] @keyword
[(template_interpolation_start) (template_interpolation_end) (template_directive_start) (template_directive_end)] @punctuation.special
["!" "!=" "%" "&&" "*" "+" "-" "/" "<" "<=" "==" "=>" ">" ">=" "?" ":" "||" "="] @operator
["(" ")" "[" "]" "{" "}"] @punctuation.bracket
["," "." ".*" "[*]"] @punctuation.delimiter
"#;
    build(tree_sitter_hcl::LANGUAGE.into(), "hcl", HIGHLIGHTS, "")
}

/// The block grammar, handing each block's text to [`MARKDOWN_INLINE`]. The block lexer already
/// cuts backticks and brackets out of that text as children, so the injection must keep them.
/// Upstream colours no table: here its pipes and delimiter row are punctuation, its cells inline.
fn markdown() -> Option<HighlightConfiguration> {
    const TABLES: &str = r#"(pipe_table_header "|" @punctuation.delimiter)
(pipe_table_row "|" @punctuation.delimiter)
(pipe_table_delimiter_row) @punctuation.delimiter
"#;
    const INLINE: &str = r#"([(inline) (pipe_table_cell)] @injection.content
  (#set! injection.language "markdown_inline")
  (#set! injection.include-children))
"#;
    let highlights = format!("{}\n{TABLES}", tree_sitter_md::HIGHLIGHT_QUERY_BLOCK);
    HighlightConfiguration::new(tree_sitter_md::LANGUAGE.into(), "markdown", &highlights, INLINE, "").ok()
}

fn markdown_inline() -> Option<HighlightConfiguration> {
    build(tree_sitter_md::INLINE_LANGUAGE.into(), "markdown_inline", tree_sitter_md::HIGHLIGHT_QUERY_INLINE, "")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens_of<'a>(line: &'a str, spans: &Spans) -> Vec<(&'a str, Token)> {
        spans.iter().map(|(range, token)| (&line[range.clone()], *token)).collect()
    }

    fn by_name(name: &str) -> &'static Language {
        LANGUAGES.iter().find(|l| l.name == name).unwrap()
    }

    #[test]
    fn languages_are_found_by_extension_whatever_the_case() {
        let cases = [
            ("src/app.ts", Some("TypeScript")),
            ("src/App.TSX", Some("TSX")),
            ("web/index.mjs", Some("JavaScript")),
            ("tools/build.py", Some("Python")),
            ("package.json", Some("JSON")),
            ("scripts/release.sh", Some("Bash")),
            ("dotfiles/prompt.zsh", Some("Bash")),
            ("infra/main.tf", Some("Terraform")),
            ("infra/prod.tfvars", Some("Terraform")),
            ("deploy/job.hcl", Some("Terraform")),
            ("src/main.rs", None),
            ("Makefile", None),
            ("archive.tar.gz", None),
        ];
        for (path, name) in cases {
            assert_eq!(language_for(path, &LANGUAGES).map(|l| l.name), name, "{path}");
        }
    }

    #[test]
    fn fence_tags_name_a_language_by_name_or_extension() {
        let cases = [
            ("ts", Some("TypeScript")),
            ("typescript", Some("TypeScript")),
            ("tsx", Some("TSX")),
            ("js", Some("JavaScript")),
            ("py", Some("Python")),
            ("python", Some("Python")),
            ("JSON", Some("JSON")),
            ("sql", Some("SQL")),
            ("md", Some("Markdown")),
            ("bash", Some("Bash")),
            ("sh", Some("Bash")),
            ("zsh", Some("Bash")),
            ("terraform", Some("Terraform")),
            ("hcl", Some("Terraform")),
            ("tf", Some("Terraform")),
            ("rust", None),
            ("", None),
        ];
        for (tag, name) in cases {
            assert_eq!(language_named(tag, &LANGUAGES).map(|l| l.name), name, "{tag}");
        }
    }

    #[test]
    fn typescript_keywords_strings_and_comments_land_on_their_bytes() {
        let source = "const answer: number = 42; // the answer\nconst name = \"nina\";";
        let lines = highlight(by_name("TypeScript"), source);
        let first = tokens_of(source.lines().next().unwrap(), &lines[0]);
        assert!(first.contains(&("const", Token::Keyword)), "{first:?}");
        assert!(first.contains(&("number", Token::Type)), "{first:?}");
        assert!(first.contains(&("42", Token::Number)), "{first:?}");
        assert!(first.contains(&("// the answer", Token::Comment)), "{first:?}");
        let second = tokens_of(source.lines().nth(1).unwrap(), &lines[1]);
        assert!(second.contains(&("\"nina\"", Token::String)), "{second:?}");
    }

    #[test]
    fn sql_colours_keywords_strings_numbers_and_comments() {
        let sql = "SELECT id, count(*) FROM orders WHERE status = 'paid' AND total > 10; -- recent\n";
        let tokens = tokens_of(sql.lines().next().unwrap(), &highlight(by_name("SQL"), sql)[0]);
        assert!(tokens.contains(&("SELECT", Token::Keyword)) && tokens.contains(&("WHERE", Token::Keyword)), "{tokens:?}");
        assert!(tokens.contains(&("'paid'", Token::String)) && tokens.contains(&("10", Token::Number)), "{tokens:?}");
        assert!(tokens.contains(&("-- recent", Token::Comment)), "{tokens:?}");
        assert_eq!(language_for("db/migrations/0042_orders.SQL", &LANGUAGES).map(|l| l.name), Some("SQL"));
    }

    #[test]
    fn python_and_json_colour_their_own_tokens() {
        let py = "def charge(card):\n    return None  # later\n";
        let lines = highlight(by_name("Python"), py);
        let first = tokens_of(py.lines().next().unwrap(), &lines[0]);
        assert!(first.contains(&("def", Token::Keyword)) && first.contains(&("charge", Token::Function)), "{first:?}");
        let second = tokens_of(py.lines().nth(1).unwrap(), &lines[1]);
        assert!(second.contains(&("return", Token::Keyword)) && second.contains(&("# later", Token::Comment)), "{second:?}");
        let json = "{\"name\": \"revu\", \"stars\": 3, \"public\": false}";
        let tokens = tokens_of(json, &highlight(by_name("JSON"), json)[0]);
        assert!(tokens.contains(&("\"revu\"", Token::String)), "{tokens:?}");
        assert!(tokens.contains(&("3", Token::Number)) && tokens.contains(&("false", Token::Constant)), "{tokens:?}");
    }

    #[test]
    fn bash_colours_keywords_strings_and_comments() {
        let sh = "if [ -n \"$TOKEN\" ]; then # set by ci\n  echo 'ready'\nfi\n";
        let lines = highlight(by_name("Bash"), sh);
        let line = |i: usize| tokens_of(sh.lines().nth(i).unwrap(), &lines[i]);
        assert!(line(0).contains(&("if", Token::Keyword)) && line(0).contains(&("then", Token::Keyword)), "{:?}", line(0));
        assert!(line(0).contains(&("# set by ci", Token::Comment)), "{:?}", line(0));
        assert!(line(1).contains(&("echo", Token::Function)) && line(1).contains(&("'ready'", Token::String)), "{:?}", line(1));
        assert!(line(2).contains(&("fi", Token::Keyword)), "{:?}", line(2));
    }

    #[test]
    fn terraform_colours_blocks_strings_numbers_and_comments() {
        let tf = "resource \"acme_widget\" \"main\" { # the one widget\n  count = 2\n  name  = var.name\n  tags  = merge(local.tags, { team = \"nina\" })\n}\n";
        let lines = highlight(by_name("Terraform"), tf);
        let line = |i: usize| tokens_of(tf.lines().nth(i).unwrap(), &lines[i]);
        assert!(line(0).contains(&("resource", Token::Keyword)) && line(0).contains(&("\"acme_widget\"", Token::String)), "{:?}", line(0));
        assert!(line(0).contains(&("# the one widget", Token::Comment)), "{:?}", line(0));
        assert!(line(1).contains(&("count", Token::Function)) && line(1).contains(&("2", Token::Number)), "{:?}", line(1));
        assert!(line(2).contains(&("var", Token::Constant)) && line(2).contains(&("name", Token::Function)), "{:?}", line(2));
        assert!(
            line(3).contains(&("team", Token::Function))
                && line(3).contains(&("merge", Token::Function))
                && line(3).contains(&("\"nina\"", Token::String)),
            "{:?}",
            line(3)
        );
    }

    #[test]
    fn markdown_colours_headings_inline_code_links_and_table_pipes() {
        let md = "## Setup\nRun `make` then read [the guide](docs/guide.md).\n| name | cost |\n|:-----|-----:|\n";
        let lines = highlight(by_name("Markdown"), md);
        let line = |i: usize| tokens_of(md.lines().nth(i).unwrap(), &lines[i]);
        assert!(line(0).contains(&("##", Token::Punctuation)) && line(0).contains(&("Setup", Token::Keyword)), "{:?}", line(0));
        assert!(line(1).contains(&("make", Token::String)) && line(1).contains(&("the guide", Token::Function)), "{:?}", line(1));
        assert!(line(1).contains(&("docs/guide.md", Token::Type)), "{:?}", line(1));
        assert_eq!(line(2).iter().filter(|(text, token)| *text == "|" && *token == Token::Punctuation).count(), 3, "{:?}", line(2));
        assert_eq!(line(3), [("|:-----|-----:|", Token::Punctuation)]);
        assert!(is_markdown("docs/README.markdown") && is_markdown("CHANGELOG.MD") && !is_markdown("notes.txt"));
    }

    #[test]
    fn a_hunk_starting_mid_function_still_colours() {
        let fragment = "    const total = items.reduce((sum, item) => sum + item.price, 0);\n    return total;\n}";
        let lines = highlight(by_name("TypeScript"), fragment);
        assert_eq!(lines.len(), 3);
        let first = tokens_of(fragment.lines().next().unwrap(), &lines[0]);
        assert!(first.contains(&("const", Token::Keyword)), "{first:?}");
        let second = tokens_of(fragment.lines().nth(1).unwrap(), &lines[1]);
        assert!(second.contains(&("return", Token::Keyword)), "{second:?}");
    }

    #[test]
    fn a_token_across_lines_is_split_per_line() {
        let source = "x = \"\"\"one\ntwo\"\"\"\n";
        let lines = highlight(by_name("Python"), source);
        assert!(tokens_of("two\"\"\"", &lines[1]).contains(&("two\"\"\"", Token::String)), "{:?}", lines[1]);
    }

    #[test]
    fn every_grammar_query_builds() {
        for language in LANGUAGES.iter().chain([&MARKDOWN_INLINE]) {
            assert!((language.config)().is_some(), "{} query does not build", language.name);
        }
    }

    #[test]
    fn looking_up_a_language_loads_no_grammar() {
        fn never() -> Option<HighlightConfiguration> {
            panic!("a lookup must not build the grammar")
        }
        static ONLY: [Language; 1] = [Language::new("Never", &["never"], never)];
        assert_eq!(language_for("a.never", &ONLY).map(|l| l.name), Some("Never"));
        assert_eq!(language_for("a.rs", &ONLY).map(|l| l.name), None);
        assert!(ONLY[0].loaded.get().is_none());
    }

    #[test]
    fn loading_a_language_builds_its_grammar_before_any_highlight() {
        static ONLY: [Language; 1] = [Language::new("JSON", &["json"], json)];
        load(&ONLY[0]);
        assert!(ONLY[0].loaded.get().is_some_and(Option::is_some));
    }
}
