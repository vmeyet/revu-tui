use super::target;
use crate::cli::ApproveArgs;
use crate::ctx::Ctx;
use crate::forge::ApprovalChange;
use anyhow::{Result, bail};

/// Approves the MR while it is open, or takes the approval back with `--undo`.
pub async fn run(ctx: &Ctx, args: ApproveArgs) -> Result<()> {
    let key = target::resolve(&ctx.forge, args.mr.as_deref()).await?;
    let (change, verb) = if args.undo { (ApprovalChange::Unapprove, "unapproved") } else { (ApprovalChange::Approve, "approved") };
    let name = ctx.forge.kind().reference(key.number);
    if let Some(reason) = ctx.forge.mr(&key).await?.state.finished_reason() {
        bail!("cannot approve {name}: {reason}");
    }
    ctx.forge.approve(&key, change).await?;
    if ctx.json {
        return crate::ctx::emit(&serde_json::json!({"project": key.project, "number": key.number, "approved": !args.undo}));
    }
    println!("{verb} {name}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::show::tests::{ctx, gitlab_on};
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn a_merged_mr_is_not_approved() {
        let server = MockServer::start().await;
        let mr_path = "/api/v4/projects/acme%2Fwidgets/merge_requests/42";
        let mr = serde_json::json!({"id": 1042, "iid": 42, "project_id": 7, "title": "feat: charge cards", "state": "merged", "draft": false,
            "author": {"id": 5, "username": "omar", "name": "Omar"}, "source_branch": "feat/checkout", "target_branch": "main",
            "web_url": "https://gitlab.com/acme/widgets/-/merge_requests/42", "updated_at": "2026-09-22T10:00:00Z", "sha": "bbbb",
            "diff_refs": {"base_sha": "aaaa", "head_sha": "bbbb", "start_sha": "aaaa"}});
        for (at, answer) in [("", mr), ("/approvals", serde_json::json!({"approved": false}))] {
            let answered = ResponseTemplate::new(200).set_body_json(answer);
            Mock::given(method("GET")).and(path(format!("{mr_path}{at}"))).respond_with(answered).mount(&server).await;
        }
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(201)).expect(0).mount(&server).await;
        let args = ApproveArgs { mr: Some("acme/widgets!42".into()), undo: false };
        let refused = run(&ctx(gitlab_on(&server), crate::auth::HostOrigin::Named), args).await.unwrap_err();
        assert_eq!(refused.to_string(), "cannot approve !42: this MR is merged");
    }
}
