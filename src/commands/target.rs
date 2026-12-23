use crate::auth::PickedHost;
use crate::ctx::Ctx;
use crate::forge::MrKey;
use crate::mrref::{MrLink, MrRef, ProjectRef, Target};
use anyhow::{Context, Result, ensure};

/// The MR whatever the user typed names: a reference, a URL, or the open MR of the current branch.
/// A URL of another host is refused, and so is the checkout of another one: their MR may be another one on this host.
pub(crate) async fn resolve(ctx: &Ctx, arg: Option<&str>) -> Result<MrKey> {
    let forge = &ctx.forge;
    if let Some(link) = arg.and_then(MrLink::parse) {
        let (host, asked) = (link.host.as_str(), forge.host());
        ensure!(host.eq_ignore_ascii_case(asked), "this link is on {host} and revu asks {asked}: pass --host {host}");
    }
    let cwd = std::env::current_dir()?;
    let asked = PickedHost { name: ctx.credentials.host.clone(), origin: ctx.host_origin };
    match Target::from_arg(arg, &cwd, &asked)? {
        Target::Mr(MrRef { project: ProjectRef::Id(id), number }) => Ok(MrKey::new(forge.project_path(id).await?, number)),
        Target::Mr(MrRef { project: ProjectRef::Path(path), number }) => Ok(MrKey::new(path, number)),
        Target::Branch { project, branch } => {
            let number = forge.mr_for_branch(&project, &branch).await?.with_context(|| format!("no open MR for branch {branch}"))?;
            Ok(MrKey::new(project, number))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::{Credentials, HostOrigin};
    use crate::commands::show::tests::ctx;
    use crate::forge::{Forge, Kind};

    async fn on_gitlab(link: &str) -> Result<MrKey> {
        let forge = Forge::connect(Kind::GitLab, &Credentials { host: "gitlab.com".into(), token: "glpat-xxxx".into() }).unwrap();
        resolve(&ctx(forge, HostOrigin::Named), Some(link)).await
    }

    #[tokio::test]
    async fn a_link_of_the_host_revu_asks_names_its_mr_in_any_case() {
        let key = on_gitlab("https://GitLab.com/acme/widgets/-/merge_requests/42").await.unwrap();
        assert_eq!(key, MrKey::new("acme/widgets", 42));
    }

    #[tokio::test]
    async fn a_link_of_another_host_is_refused_and_names_no_mr_of_this_one() {
        let refused = on_gitlab("https://github.com/acme/widgets/pull/42").await.unwrap_err();
        assert_eq!(refused.to_string(), "this link is on github.com and revu asks gitlab.com: pass --host github.com");
    }
}
