//! The desktop programs revu hands a link or a copy to: `open` and `pbcopy` on macOS, `xdg-open` and
//! `wl-copy`, `xclip` or `xsel` on Linux.
use anyhow::{Context, Result, ensure};
use std::process::Stdio;
use tokio::io::AsyncWriteExt;

const OPENER: &str = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };

/// Each Linux clipboard program with the display variable it needs, in the order revu tries them.
const LINUX_CLIPBOARDS: [(&str, &str, &[&str]); 3] = [
    ("WAYLAND_DISPLAY", "wl-copy", &[]),
    ("DISPLAY", "xclip", &["-selection", "clipboard"]),
    ("DISPLAY", "xsel", &["--clipboard", "--input"]),
];

/// Opens `url` in the browser. Nothing of the screen goes to the opener: `xdg-open` may run the browser
/// in the foreground, which would print over the TUI, and a terminal browser would fight it for the keys.
pub(crate) async fn open_url(url: &str) -> Result<()> {
    ensure!(is_web(url), "revu only opens http and https links, not {url}");
    let status = quiet(tokio::process::Command::new(OPENER).arg(url)).status().await.with_context(|| format!("running {OPENER}"))?;
    ensure!(status.success(), "{OPENER} failed");
    Ok(())
}

/// Whether `url` is a web page: the forge writes most links revu opens or prints, and any other scheme, `file:` or an
/// app's own, would launch a program instead of a page.
pub(crate) fn is_web(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|url| matches!(url.scheme(), "http" | "https"))
}

/// A program kept off the screen: its output would print over the TUI.
fn quiet(command: &mut tokio::process::Command) -> &mut tokio::process::Command {
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
}

/// The program that writes the system clipboard from its stdin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Clipboard {
    program: String,
    args: &'static [&'static str],
}

impl Clipboard {
    /// `pbcopy` on macOS, else the first Linux one the session can reach.
    pub(crate) fn detect(env: impl Fn(&str) -> Option<String>, locate: impl Fn(&str) -> Option<String>) -> Option<Self> {
        if cfg!(target_os = "macos") {
            return Some(Self { program: "pbcopy".to_owned(), args: &[] });
        }
        Self::from_display(env, locate)
    }

    fn from_display(env: impl Fn(&str) -> Option<String>, locate: impl Fn(&str) -> Option<String>) -> Option<Self> {
        let session = |name: &str| env(name).is_some_and(|value| !value.is_empty());
        LINUX_CLIPBOARDS
            .iter()
            .filter(|(display, ..)| session(display))
            .find_map(|&(_, name, args)| locate(name).map(|program| Self { program, args }))
    }

    /// Puts `text` on the system clipboard.
    pub(crate) async fn write(&self, text: &str) -> Result<()> {
        let program = &self.program;
        let mut child = quiet(&mut self.command()).stdin(Stdio::piped()).spawn().with_context(|| format!("running {program}"))?;
        let mut stdin = child.stdin.take().with_context(|| format!("{program} took no input"))?;
        stdin.write_all(text.as_bytes()).await?;
        drop(stdin);
        ensure!(child.wait().await?.success(), "{program} failed");
        Ok(())
    }

    fn command(&self) -> tokio::process::Command {
        let mut command = tokio::process::Command::new(&self.program);
        command.args(self.args);
        command
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| pairs.iter().find(|(key, _)| *key == name).map(|(_, value)| (*value).to_owned())
    }

    fn installed<'a>(programs: &'a [&'a str]) -> impl Fn(&str) -> Option<String> + 'a {
        move |program| programs.contains(&program).then(|| format!("/usr/bin/{program}"))
    }

    fn words(clipboard: &Clipboard) -> Vec<String> {
        let command = clipboard.command();
        let command = command.as_std();
        std::iter::once(command.get_program()).chain(command.get_args()).map(|word| word.to_string_lossy().into_owned()).collect()
    }

    /// Never polled, so nothing runs: the types alone prove the helpers wait without blocking a runtime thread.
    #[test]
    fn the_helpers_are_futures_so_they_never_block_the_runtime() {
        fn future<F: Future<Output = Result<()>>>(_: F) {}
        let clipboard = Clipboard { program: "pbcopy".to_owned(), args: &[] };
        future(open_url("https://gitlab.com"));
        future(clipboard.write("text"));
    }

    #[test]
    fn http_and_https_links_are_web_pages() {
        assert!(is_web("https://gitlab.com/acme/widgets") && is_web("http://ci.example/42"));
    }

    #[test]
    fn a_link_of_any_other_scheme_is_not_a_web_page() {
        let others = ["file:///tmp/x.command", "mailto:nina@example.com", "vscode://file/etc", "-a Terminal", "javascript:alert(1)"];
        assert!(others.iter().all(|url| !is_web(url)), "{others:?}");
    }

    #[tokio::test]
    async fn a_link_that_is_not_a_web_page_is_refused_before_anything_runs() {
        let refused = open_url("file:///tmp/x.command").await.unwrap_err();
        assert_eq!(refused.to_string(), "revu only opens http and https links, not file:///tmp/x.command");
    }

    #[test]
    fn under_wayland_wl_copy_writes_the_clipboard() {
        let clipboard =
            Clipboard::from_display(env(&[("WAYLAND_DISPLAY", "wayland-0"), ("DISPLAY", ":0")]), installed(&["wl-copy", "xclip"]));
        assert_eq!(words(&clipboard.unwrap()), ["/usr/bin/wl-copy"]);
    }

    #[test]
    fn under_x11_xclip_comes_before_xsel() {
        let both = Clipboard::from_display(env(&[("DISPLAY", ":0")]), installed(&["wl-copy", "xclip", "xsel"]));
        assert_eq!(words(&both.unwrap()), ["/usr/bin/xclip", "-selection", "clipboard"]);
        let xsel = Clipboard::from_display(env(&[("DISPLAY", ":0")]), installed(&["xsel"]));
        assert_eq!(words(&xsel.unwrap()), ["/usr/bin/xsel", "--clipboard", "--input"]);
    }

    #[test]
    fn without_a_display_or_a_program_there_is_no_clipboard_program() {
        assert_eq!(Clipboard::from_display(env(&[]), installed(&["wl-copy", "xclip", "xsel"])), None, "over ssh");
        assert_eq!(Clipboard::from_display(env(&[("DISPLAY", "")]), installed(&["xclip"])), None, "an empty DISPLAY");
        assert_eq!(Clipboard::from_display(env(&[("WAYLAND_DISPLAY", "wayland-0")]), installed(&[])), None, "nothing installed");
    }
}
