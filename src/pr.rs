//! One pull request in detail, and the edits the pull request view makes (GitHub).
//!
//! Reading gathers what the view shows in one go (description, commits with their
//! co-authors, comments, reviews, checks, files); edits are single API calls. Everything
//! here is blocking and runs on a background thread. Other services are listed and created
//! in `forge.rs`; this detailed view needs GitHub's API for now.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use serde_json::{Value, json};

use crate::access;
use crate::diff::{DiffLine, LineKind, ParsedDiff};
use crate::forge::{self, Forge, RemoteRepo, text_at};

#[derive(Clone, Debug, Default)]
pub struct PrCommit {
    pub sha: String,
    pub summary: String,
    pub author: String,
    /// "Name <email>" from the `Co-authored-by:` trailers.
    pub coauthors: Vec<String>,
    /// Author date, Unix seconds (0 when GitHub sent none).
    pub when: i64,
    /// More than one parent: a merge brought into the pull request's branch.
    pub merge: bool,
}

#[derive(Clone, Debug, Default)]
pub struct PrComment {
    pub author: String,
    pub body: String,
    pub when: String,
}

#[derive(Clone, Debug, Default)]
pub struct PrCheck {
    pub name: String,
    /// "success", "failure", "pending", "neutral", "skipped"…
    pub state: String,
    /// What ran it ("GitHub Actions"), empty for a plain commit status.
    pub app: String,
    /// One line on the outcome: the run's output title or the status description.
    pub summary: String,
    /// Its page (logs), empty when GitHub gave none.
    pub url: String,
    /// How long it ran, once finished.
    pub seconds: Option<i64>,
}

/// The four ways a check can stand, in the order the Checks page lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CheckOutcome {
    Failed,
    Running,
    Passed,
    Skipped,
}

impl PrCheck {
    pub fn outcome(&self) -> CheckOutcome {
        match self.state.as_str() {
            "success" => CheckOutcome::Passed,
            "failure" | "error" | "timed_out" | "cancelled" | "action_required" | "startup_failure" => CheckOutcome::Failed,
            "pending" | "queued" | "in_progress" | "waiting" | "requested" => CheckOutcome::Running,
            _ => CheckOutcome::Skipped,
        }
    }
}

/// GitHub's ISO time ("2026-11-02T03:23:00Z") as Unix seconds.
pub(crate) fn unix_time(iso: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(iso).ok().map(|t| t.timestamp())
}

#[derive(Clone, Debug, Default)]
pub struct PrFile {
    pub path: String,
    /// The old name of a renamed file, empty otherwise.
    pub previous_path: String,
    pub additions: u64,
    pub deletions: u64,
    /// "added", "removed", "modified", "renamed"…
    pub status: String,
    /// The change, parsed on the network thread. `None` when GitHub sent no patch: a binary
    /// file, or one too big for its API (the web page still shows it).
    pub diff: Option<ParsedDiff>,
    /// The patch as GitHub sent it (hunks only), for the exact text of a line.
    pub patch: String,
}

impl PrFile {
    /// One-letter status, like the file lists of the rest of the app.
    pub fn letter(&self) -> &'static str {
        match self.status.as_str() {
            "added" => "A",
            "removed" => "D",
            "renamed" => "R",
            "copied" => "C",
            _ => "M",
        }
    }
}

/// Which version of the file a review comment is attached to: GitHub's `side`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum DiffSide {
    /// The old version: a removed line.
    Left,
    /// The new version: an added or unchanged line.
    #[default]
    Right,
}

impl DiffSide {
    pub fn api(self) -> &'static str {
        match self {
            DiffSide::Left => "LEFT",
            DiffSide::Right => "RIGHT",
        }
    }

    /// Where a comment on `line` attaches, or `None` for a "no newline" note.
    pub fn anchor(line: &DiffLine) -> Option<(DiffSide, u32)> {
        match line.kind {
            LineKind::Removed => line.old_no.map(|n| (DiffSide::Left, n)),
            LineKind::Added | LineKind::Context => line.new_no.map(|n| (DiffSide::Right, n)),
            LineKind::Note => None,
        }
    }
}

/// A comment on one line of the diff (GitHub "review comment").
#[derive(Clone, Debug, Default)]
pub struct ReviewComment {
    pub id: u64,
    /// The first comment of the thread this one answers.
    pub reply_to: Option<u64>,
    pub path: String,
    /// `None` once the line changed in a later push ("outdated").
    pub line: Option<u32>,
    pub side: DiffSide,
    pub author: String,
    pub body: String,
    pub when: String,
}

/// Everything the pull request view shows.
#[derive(Clone, Debug, Default)]
pub struct PrDetail {
    pub number: u64,
    pub title: String,
    pub body: String,
    /// "open", "closed" or "merged".
    pub state: String,
    pub draft: bool,
    pub author: String,
    pub source: String,
    pub target: String,
    pub url: String,
    pub created: String,
    pub additions: u64,
    pub deletions: u64,
    /// `None` while GitHub is still computing it.
    pub mergeable: Option<bool>,
    pub reviewers: Vec<String>,
    /// (reviewer, "APPROVED" / "CHANGES_REQUESTED" / "COMMENTED").
    pub reviews: Vec<(String, String)>,
    pub assignees: Vec<String>,
    pub labels: Vec<String>,
    pub milestone: Option<String>,
    pub commits: Vec<PrCommit>,
    pub comments: Vec<PrComment>,
    pub checks: Vec<PrCheck>,
    pub files: Vec<PrFile>,
    /// Line comments of every review, threads in order.
    pub review_comments: Vec<ReviewComment>,
    /// Last commit of the source branch: new line comments are made against it.
    pub head_sha: String,
    /// For the draft switch (GitHub's GraphQL id).
    pub node_id: String,
}

impl PrDetail {
    /// Everyone who co-wrote a commit of this pull request, once each.
    pub fn coauthors(&self) -> Vec<String> {
        let mut v: Vec<String> = Vec::new();
        for c in self.commits.iter().flat_map(|c| &c.coauthors) {
            if !v.contains(c) {
                v.push(c.clone());
            }
        }
        v
    }

    /// Line comments on `path` that start a thread (replies are found by [`Self::replies`]).
    pub fn threads<'a>(&'a self, path: &'a str) -> impl Iterator<Item = &'a ReviewComment> + 'a {
        self.review_comments.iter().filter(move |c| c.path == path && c.reply_to.is_none())
    }

    /// How many checks are in each outcome: failed, running, passed, skipped.
    pub fn check_counts(&self) -> [usize; 4] {
        let mut n = [0; 4];
        for c in &self.checks {
            n[c.outcome() as usize] += 1;
        }
        n
    }

    pub fn replies(&self, id: u64) -> impl Iterator<Item = &ReviewComment> + '_ {
        self.review_comments.iter().filter(move |c| c.reply_to == Some(id))
    }

    /// Author, commenters, reviewers and commit authors, once each.
    pub fn participants(&self) -> Vec<String> {
        let mut v = vec![self.author.clone()];
        let others = self.comments.iter().map(|c| &c.author).chain(self.reviews.iter().map(|r| &r.0)).chain(self.commits.iter().map(|c| &c.author));
        for p in others {
            if !p.is_empty() && !v.contains(p) {
                v.push(p.clone());
            }
        }
        v
    }
}

/// Line `no` of the old (`Left`) or new (`Right`) version inside a hunks-only patch, as is.
pub fn patch_line(patch: &str, side: DiffSide, no: u32) -> Option<String> {
    let (mut old, mut new) = (0u32, 0u32);
    for line in patch.lines() {
        if let Some(rest) = line.strip_prefix("@@ -") {
            // "@@ -12,7 +12,9 @@ context"
            let mut parts = rest.split(' ');
            old = parts.next()?.split(',').next()?.parse().ok()?;
            new = parts.next()?.trim_start_matches('+').split(',').next()?.parse().ok()?;
            continue;
        }
        let (text, on_left, on_right) = match line.chars().next() {
            Some('+') => (&line[1..], false, true),
            Some('-') => (&line[1..], true, false),
            Some('\\') => continue,
            Some(_) => (&line[1..], true, true),
            None => ("", true, true),
        };
        let hit = match side {
            DiffSide::Left => on_left && old == no,
            DiffSide::Right => on_right && new == no,
        };
        if hit {
            return Some(text.to_string());
        }
        old += u32::from(on_left);
        new += u32::from(on_right);
    }
    None
}

/// `Co-authored-by: Name <email>` trailers of a commit message (any case), in order.
pub fn coauthors_of(message: &str) -> Vec<String> {
    message
        .lines()
        .filter_map(|l| {
            let l = l.trim();
            let (key, value) = l.split_once(':')?;
            key.trim().eq_ignore_ascii_case("co-authored-by").then(|| value.trim().to_string()).filter(|v| !v.is_empty())
        })
        .collect()
}

/// The repository and its sign-in, for GitHub only.
fn github(dir: &Path) -> Result<(RemoteRepo, Option<(String, String)>, String), String> {
    let repo = forge::repo_of(dir)?;
    if repo.forge != Forge::GitHub {
        return Err(format!("The pull request view works with GitHub for now; open this {} in the browser.", repo.forge.noun()));
    }
    let cred = access::api_credential(&repo.host, false);
    let base = format!("{}/repos/{}", forge::github_api(&repo), repo.path);
    Ok((repo, cred, base))
}

fn list(v: &Value) -> Vec<Value> {
    v.as_array().cloned().unwrap_or_default()
}

/// Every page of a GitHub list (100 a page), up to 3 000 items: enough for any review.
fn all_pages(get: impl Fn(String) -> Result<Value, String>, path: &str) -> Vec<Value> {
    let mut out = Vec::new();
    for page in 1..=30 {
        let sep = if path.contains('?') { '&' } else { '?' };
        let batch = list(&get(format!("{path}{sep}per_page=100&page={page}")).unwrap_or_default());
        let last = batch.len() < 100;
        out.extend(batch);
        if last {
            break;
        }
    }
    out
}

/// Reads one pull request with everything the view shows.
pub fn detail(dir: &Path, number: u64) -> Result<PrDetail, String> {
    let (repo, cred, base) = github(dir)?;
    let get = |path: String| forge::call("GET", &format!("{base}{path}"), &repo, &cred, None);
    let p = get(format!("/pulls/{number}"))?;
    let merged = p["merged"].as_bool().unwrap_or(false);
    let mut d = PrDetail {
        number,
        title: text_at(&p, &["title"]),
        body: text_at(&p, &["body"]),
        state: if merged { "merged".into() } else { text_at(&p, &["state"]) },
        draft: p["draft"].as_bool().unwrap_or(false),
        author: text_at(&p, &["user", "login"]),
        source: text_at(&p, &["head", "ref"]),
        target: text_at(&p, &["base", "ref"]),
        url: text_at(&p, &["html_url"]),
        created: text_at(&p, &["created_at"]).replace('T', " ").trim_end_matches('Z').to_string(),
        additions: p["additions"].as_u64().unwrap_or(0),
        deletions: p["deletions"].as_u64().unwrap_or(0),
        mergeable: p["mergeable"].as_bool(),
        reviewers: list(&p["requested_reviewers"]).iter().map(|r| text_at(r, &["login"])).collect(),
        assignees: list(&p["assignees"]).iter().map(|r| text_at(r, &["login"])).collect(),
        labels: list(&p["labels"]).iter().map(|l| text_at(l, &["name"])).collect(),
        milestone: Some(text_at(&p, &["milestone", "title"])).filter(|m| !m.is_empty()),
        node_id: text_at(&p, &["node_id"]),
        ..Default::default()
    };
    // The rest is best effort: a missing part leaves its list empty rather than failing.
    d.commits = list(&get(format!("/pulls/{number}/commits?per_page=100")).unwrap_or_default())
        .iter()
        .map(|c| {
            let message = text_at(c, &["commit", "message"]);
            let login = text_at(c, &["author", "login"]);
            PrCommit {
                sha: text_at(c, &["sha"]),
                summary: message.lines().next().unwrap_or_default().to_string(),
                author: if login.is_empty() { text_at(c, &["commit", "author", "name"]) } else { login },
                coauthors: coauthors_of(&message),
                when: unix_time(&text_at(c, &["commit", "author", "date"])).unwrap_or(0),
                merge: c["parents"].as_array().is_some_and(|p| p.len() > 1),
            }
        })
        .collect();
    d.comments = list(&get(format!("/issues/{number}/comments?per_page=100")).unwrap_or_default())
        .iter()
        .map(|c| PrComment { author: text_at(c, &["user", "login"]), body: text_at(c, &["body"]), when: text_at(c, &["created_at"]).replace('T', " ").trim_end_matches('Z').to_string() })
        .collect();
    d.reviews = list(&get(format!("/pulls/{number}/reviews?per_page=100")).unwrap_or_default())
        .iter()
        .map(|r| (text_at(r, &["user", "login"]), text_at(r, &["state"])))
        .filter(|(_, s)| s != "PENDING")
        .collect();
    d.files = all_pages(get, &format!("/pulls/{number}/files"))
        .iter()
        .map(|f| PrFile {
            path: text_at(f, &["filename"]),
            previous_path: text_at(f, &["previous_filename"]),
            additions: f["additions"].as_u64().unwrap_or(0),
            deletions: f["deletions"].as_u64().unwrap_or(0),
            status: text_at(f, &["status"]),
            diff: f["patch"].as_str().map(ParsedDiff::parse),
            patch: text_at(f, &["patch"]),
        })
        .collect();
    d.review_comments = all_pages(get, &format!("/pulls/{number}/comments"))
        .iter()
        .map(|c| ReviewComment {
            id: c["id"].as_u64().unwrap_or(0),
            reply_to: c["in_reply_to_id"].as_u64(),
            path: text_at(c, &["path"]),
            line: c["line"].as_u64().map(|n| n as u32),
            side: if text_at(c, &["side"]) == "LEFT" { DiffSide::Left } else { DiffSide::Right },
            author: text_at(c, &["user", "login"]),
            body: text_at(c, &["body"]),
            when: text_at(c, &["created_at"]).replace('T', " ").trim_end_matches('Z').to_string(),
        })
        .collect();
    let head = text_at(&p, &["head", "sha"]);
    d.head_sha = head.clone();
    if let Ok(runs) = get(format!("/commits/{head}/check-runs?per_page=100")) {
        d.checks = list(&runs["check_runs"])
            .iter()
            .map(|r| {
                let conclusion = text_at(r, &["conclusion"]);
                let started = unix_time(&text_at(r, &["started_at"]));
                let ended = unix_time(&text_at(r, &["completed_at"]));
                PrCheck {
                    name: text_at(r, &["name"]),
                    // Not finished yet: no conclusion, only a status ("queued", "in_progress").
                    state: if conclusion.is_empty() { text_at(r, &["status"]) } else { conclusion },
                    app: text_at(r, &["app", "name"]),
                    summary: text_at(r, &["output", "title"]),
                    url: text_at(r, &["html_url"]),
                    seconds: started.zip(ended).map(|(a, b)| (b - a).max(0)),
                }
            })
            .collect();
    }
    if let Ok(status) = get(format!("/commits/{head}/status")) {
        d.checks.extend(list(&status["statuses"]).iter().map(|s| PrCheck {
            name: text_at(s, &["context"]),
            state: text_at(s, &["state"]),
            summary: text_at(s, &["description"]),
            url: text_at(s, &["target_url"]),
            ..Default::default()
        }));
    }
    Ok(d)
}

/// A line comment being written, or kept for the review ("pending").
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LineDraft {
    pub path: String,
    pub line: u32,
    pub side: DiffSide,
    /// Answers this thread instead of starting one.
    pub reply_to: Option<u64>,
    pub text: String,
}

impl LineDraft {
    /// Same place in the diff (the text may differ).
    pub fn at(&self, path: &str, side: DiffSide, line: u32) -> bool {
        self.reply_to.is_none() && self.path == path && self.side == side && self.line == line
    }
}

/// What a submitted review says overall.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ReviewVerdict {
    #[default]
    Comment,
    Approve,
    RequestChanges,
}

impl ReviewVerdict {
    pub fn api(self) -> &'static str {
        match self {
            ReviewVerdict::Comment => "COMMENT",
            ReviewVerdict::Approve => "APPROVE",
            ReviewVerdict::RequestChanges => "REQUEST_CHANGES",
        }
    }
}

/// A read pull request, shared so drawing a frame doesn't copy every patch, or why it failed.
pub type Loaded = Result<Arc<PrDetail>, String>;

/// The pull request view open in a tab, with what is being typed in it.
#[derive(Clone, Debug, Default)]
pub struct PrView {
    pub number: u64,
    /// `None` while loading.
    pub detail: Option<Loaded>,
    /// 0 overview, 1 commits, 2 checks, 3 files changed.
    pub page: usize,
    pub title_edit: Option<String>,
    pub body_edit: Option<String>,
    pub comment: String,
    /// 0 merge commit, 1 squash, 2 rebase.
    pub merge_method: usize,
    pub labels_edit: Option<String>,
    pub reviewer_add: String,
    pub assignee_add: String,
    /// An edit is on its way.
    pub busy: bool,

    // Files changed (the code review).
    /// Old and new side by side, rather than one column.
    pub split: bool,
    /// Files ticked "Viewed": folded, and counted in the progress. Kept for this view only.
    pub viewed: HashSet<String>,
    /// Files folded by hand.
    pub folded: HashSet<String>,
    /// Large diffs the reviewer asked to see anyway.
    pub unfolded_big: HashSet<String>,
    /// The comment box open under a line, if any.
    pub composer: Option<LineDraft>,
    /// Line comments kept for the review, sent together when it is submitted.
    pub pending: Vec<LineDraft>,
    /// The "Finish your review" box is open.
    pub review_open: bool,
    pub review_body: String,
    pub verdict: ReviewVerdict,
    /// A file picked in the file list: the diff scrolls to it on the next frame.
    pub scroll_to: Option<String>,
    /// The comment box was just opened: give it the keyboard.
    pub focus_composer: bool,
}

impl PrView {
    pub fn new(number: u64) -> Self {
        Self { number, split: true, ..Default::default() }
    }
}

/// One change made from the pull request view.
#[derive(Clone, Debug)]
pub enum PrEdit {
    Title(String),
    Body(String),
    Comment(String),
    /// Close (`false`) or reopen (`true`).
    Open(bool),
    /// "merge", "squash" or "rebase".
    Merge(String),
    Labels(Vec<String>),
    AddReviewer(String),
    RemoveReviewer(String),
    AddAssignee(String),
    RemoveAssignee(String),
    /// Draft (`true`) or ready for review (`false`), by node id.
    Draft(bool, String),
    /// One line comment, or a reply to a thread, sent at once (against commit `commit`).
    LineComment { commit: String, draft: LineDraft },
    /// A whole review: its verdict, summary and the pending line comments.
    Review { commit: String, verdict: ReviewVerdict, body: String, comments: Vec<LineDraft> },
}

impl PrEdit {
    /// What the toast says once it's done.
    pub fn done_text(&self) -> String {
        match self {
            PrEdit::Title(_) => "Title saved".into(),
            PrEdit::Body(_) => "Description saved".into(),
            PrEdit::Comment(_) => "Comment posted".into(),
            PrEdit::Open(true) => "Pull request reopened".into(),
            PrEdit::Open(false) => "Pull request closed".into(),
            PrEdit::Merge(_) => "Pull request merged".into(),
            PrEdit::Labels(_) => "Labels saved".into(),
            PrEdit::AddReviewer(r) => format!("Review requested from {r}"),
            PrEdit::RemoveReviewer(r) => format!("{r} removed from the reviewers"),
            PrEdit::AddAssignee(a) => format!("{a} assigned"),
            PrEdit::RemoveAssignee(a) => format!("{a} unassigned"),
            PrEdit::Draft(true, _) => "Converted to draft".into(),
            PrEdit::Draft(false, _) => "Ready for review".into(),
            PrEdit::LineComment { draft, .. } if draft.reply_to.is_some() => "Reply posted".into(),
            PrEdit::LineComment { .. } => "Comment posted".into(),
            PrEdit::Review { verdict: ReviewVerdict::Approve, .. } => "Review submitted: approved".into(),
            PrEdit::Review { verdict: ReviewVerdict::RequestChanges, .. } => "Review submitted: changes requested".into(),
            PrEdit::Review { .. } => "Review submitted".into(),
        }
    }
}

/// Sends one edit to GitHub.
pub fn edit(dir: &Path, number: u64, e: &PrEdit) -> Result<(), String> {
    let (repo, cred, base) = github(dir)?;
    let call = |method: &str, path: String, body: Value| forge::call(method, &format!("{base}{path}"), &repo, &cred, Some(body)).map(|_| ());
    match e {
        PrEdit::Title(t) => call("PATCH", format!("/pulls/{number}"), json!({ "title": t })),
        PrEdit::Body(b) => call("PATCH", format!("/pulls/{number}"), json!({ "body": b })),
        PrEdit::Comment(c) => call("POST", format!("/issues/{number}/comments"), json!({ "body": c })),
        PrEdit::Open(open) => call("PATCH", format!("/pulls/{number}"), json!({ "state": if *open { "open" } else { "closed" } })),
        PrEdit::Merge(method) => call("PUT", format!("/pulls/{number}/merge"), json!({ "merge_method": method })),
        PrEdit::Labels(l) => call("PUT", format!("/issues/{number}/labels"), json!({ "labels": l })),
        PrEdit::AddReviewer(r) => call("POST", format!("/pulls/{number}/requested_reviewers"), json!({ "reviewers": [r] })),
        PrEdit::RemoveReviewer(r) => call("DELETE", format!("/pulls/{number}/requested_reviewers"), json!({ "reviewers": [r] })),
        PrEdit::AddAssignee(a) => call("POST", format!("/issues/{number}/assignees"), json!({ "assignees": [a] })),
        PrEdit::RemoveAssignee(a) => call("DELETE", format!("/issues/{number}/assignees"), json!({ "assignees": [a] })),
        PrEdit::LineComment { commit, draft } => match draft.reply_to {
            Some(id) => call("POST", format!("/pulls/{number}/comments/{id}/replies"), json!({ "body": draft.text })),
            None => call(
                "POST",
                format!("/pulls/{number}/comments"),
                json!({ "body": draft.text, "commit_id": commit, "path": draft.path, "line": draft.line, "side": draft.side.api() }),
            ),
        },
        PrEdit::Review { commit, verdict, body, comments } => {
            let comments: Vec<Value> = comments.iter().map(|c| json!({ "path": c.path, "line": c.line, "side": c.side.api(), "body": c.text })).collect();
            call("POST", format!("/pulls/{number}/reviews"), json!({ "commit_id": commit, "event": verdict.api(), "body": body, "comments": comments }))
        }
        PrEdit::Draft(draft, node) => {
            // Only GitHub's GraphQL API switches a pull request to draft and back.
            let mutation = if *draft { "convertPullRequestToDraft" } else { "markPullRequestReadyForReview" };
            let query = format!("mutation($id: ID!) {{ {mutation}(input: {{pullRequestId: $id}}) {{ clientMutationId }} }}");
            let url = if repo.host == "github.com" { "https://api.github.com/graphql".to_string() } else { format!("https://{}/api/graphql", repo.host) };
            let v = forge::call("POST", &url, &repo, &cred, Some(json!({ "query": query, "variables": { "id": node } })))?;
            match v.get("errors").and_then(|e| e[0]["message"].as_str()) {
                Some(m) => Err(format!("GitHub answered: {m}")),
                None => Ok(()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATCH: &str = "@@ -8,4 +8,5 @@ fn a() {\n \tkeep\n-\told\n+\tnew one\n+\tnew two\n \tend\n\\ No newline at end of file\n";

    #[test]
    fn patch_line_finds_each_side_and_keeps_tabs() {
        assert_eq!(patch_line(PATCH, DiffSide::Left, 9).as_deref(), Some("\told"));
        assert_eq!(patch_line(PATCH, DiffSide::Right, 9).as_deref(), Some("\tnew one"));
        assert_eq!(patch_line(PATCH, DiffSide::Right, 11).as_deref(), Some("\tend"));
        assert_eq!(patch_line(PATCH, DiffSide::Left, 10).as_deref(), Some("\tend"));
        assert_eq!(patch_line(PATCH, DiffSide::Right, 40), None);
    }

    #[test]
    fn comments_anchor_like_github_removed_left_others_right() {
        let d = ParsedDiff::parse(PATCH);
        let anchors: Vec<Option<(DiffSide, u32)>> = d.hunks[0].lines.iter().map(DiffSide::anchor).collect();
        assert_eq!(
            anchors,
            vec![Some((DiffSide::Right, 8)), Some((DiffSide::Left, 9)), Some((DiffSide::Right, 9)), Some((DiffSide::Right, 10)), Some((DiffSide::Right, 11)), None]
        );
    }
}
