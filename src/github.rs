//! GitHub workspace (read-first), built on the `gh` CLI: PR list, a PR's
//! overview / checkout / diff / review threads, CI checks and their logs,
//! and the issue list. Every view is an ordinary `Results` list (the same
//! choice `:gitstatus` made), each `gh` call runs on a background thread
//! (they all hit the network), and a missing `gh`, a logged-out `gh`, or a
//! project without a GitHub remote each degrade to one clear message
//! rather than a raw stderr dump. Nothing here writes to GitHub; the one
//! local side effect is `gh pr checkout`.
use crate::{
    editor::Editor,
    results::{Entry, Results},
};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
};

/// What a background `gh` job hands back to the main thread: a list to
/// show, or the outcome of `gh pr checkout` (which needs the open buffers
/// reloaded afterwards, so it can't just be another list).
pub enum GhDone {
    Show(Result<Box<Results>, String>),
    CheckedOut(Result<String, String>),
    /// `:reviewimport`: (PR number, PR title, every review comment).
    Imported(Result<(u64, String, Vec<Value>), String>),
    /// A finished write (`:reviewpublish`): the message, and a link to copy.
    Posted(Result<(String, String), String>),
    /// `:pr`/`:branch`: a worktree is ready at this path -- switch into it
    /// and open its review (same as Enter on a `:worktrees` row). Reuses
    /// this job slot even for `:branch`, which never calls `gh`, so the
    /// two can't race each other into the same worktree at once.
    WorktreeReady(Result<PathBuf, String>),
}
pub struct GhTask {
    pub(crate) receiver: mpsc::Receiver<GhDone>,
    pub(crate) checkout: bool,
    pub(crate) ready: Option<GhDone>,
}

fn show(r: Result<Results, String>) -> GhDone {
    GhDone::Show(r.map(Box::new))
}

pub const NO_GH: &str =
    "GitHub: the `gh` CLI isn't installed (https://cli.github.com) -- the GitHub workspace needs it";
pub const NO_AUTH: &str = "GitHub: `gh` isn't logged in -- run `gh auth login` in a terminal";
pub const NO_REMOTE: &str = "GitHub: this project has no GitHub remote";
pub const NO_PR: &str = "GitHub: no pull request for the current branch (pass a number)";

/// Maps a failed `gh` run's stderr to the message shown: the three
/// expected "can't use GitHub here" cases get a fixed, actionable line;
/// anything else keeps `gh`'s own first line.
fn classify_error(sub: &str, stderr: &str) -> String {
    let lower = stderr.to_lowercase();
    if lower.contains("gh auth login")
        || lower.contains("not logged in")
        || lower.contains("authentication required")
        || lower.contains("bad credentials")
        || lower.contains("http 401")
    {
        return NO_AUTH.to_string();
    }
    if lower.contains("no git remotes")
        || lower.contains("none of the git remotes")
        || lower.contains("not a git repository")
        || lower.contains("unable to determine base repository")
    {
        return NO_REMOTE.to_string();
    }
    if lower.contains("no pull requests found for branch") {
        return NO_PR.to_string();
    }
    let first = stderr
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("failed");
    format!("gh {sub}: {first}")
}

/// Runs `gh <args>` in `root` with prompts, pagers, colors and update
/// checks off. `Ok(stdout)` on success; with `lenient`, a non-zero exit
/// that still printed something on stdout counts as success too (`gh pr
/// checks` exits 1/8 for failing/pending checks but prints the JSON).
fn gh(root: &Path, args: &[&str], lenient: bool) -> Result<String, String> {
    let out = Command::new("gh")
        .args(args)
        .current_dir(root)
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("GH_PAGER", "cat")
        .env("NO_COLOR", "1")
        .env("CLICOLOR", "0")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                NO_GH.to_string()
            } else {
                format!("gh: {e}")
            }
        })?;
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if out.status.success() || (lenient && !stdout.trim().is_empty()) {
        Ok(stdout)
    } else {
        Err(classify_error(
            args.first().copied().unwrap_or(""),
            &String::from_utf8_lossy(&out.stderr),
        ))
    }
}

/// `gh <args>` with `input` on stdin (for `gh api --input -`).
fn gh_input(root: &Path, args: &[&str], input: &[u8]) -> Result<String, String> {
    use std::io::Write;
    let mut child = Command::new("gh")
        .args(args)
        .current_dir(root)
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("GH_PAGER", "cat")
        .env("NO_COLOR", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                NO_GH.to_string()
            } else {
                format!("gh: {e}")
            }
        })?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(input);
    }
    let out = child.wait_with_output().map_err(|e| format!("gh: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let mut msg = classify_error(
            args.first().copied().unwrap_or(""),
            &String::from_utf8_lossy(&out.stderr),
        );
        let body = String::from_utf8_lossy(&out.stdout);
        if let Ok(v) = serde_json::from_str::<Value>(&body) {
            if let Some(m) = v["message"].as_str() {
                msg.push_str(&format!(" ({m}"));
                if let Some(errs) = v["errors"].as_array() {
                    for e in errs {
                        msg.push_str(&format!(
                            "; {}",
                            e.as_str()
                                .map(str::to_string)
                                .unwrap_or_else(|| e.to_string())
                        ));
                    }
                }
                msg.push(')');
            }
        }
        Err(msg)
    }
}

/// New-side (RIGHT) line ranges of every hunk in a unified diff, per path.
/// GitHub only accepts inline comments whose lines all fall in one hunk.
pub fn diff_hunks(diff: &str) -> std::collections::HashMap<String, Vec<(u64, u64)>> {
    let mut out: std::collections::HashMap<String, Vec<(u64, u64)>> = Default::default();
    let mut file: Option<String> = None;
    for line in diff.lines() {
        if let Some(p) = line.strip_prefix("+++ ") {
            file = p.strip_prefix("b/").map(str::to_string);
        } else if line.starts_with("@@") {
            // @@ -a,b +c,d @@
            let plus = line.split_whitespace().find(|w| w.starts_with('+'));
            if let (Some(f), Some(plus)) = (&file, plus) {
                let mut parts = plus[1..].split(',');
                let start: u64 = parts.next().and_then(|x| x.parse().ok()).unwrap_or(0);
                let len: u64 = parts.next().and_then(|x| x.parse().ok()).unwrap_or(1);
                if len > 0 {
                    out.entry(f.clone())
                        .or_default()
                        .push((start, start + len - 1));
                }
            }
        }
    }
    out
}

/// Splits review comments into inline comments GitHub will accept and the
/// rest, which go into the review's summary body.
pub fn plan_publish(
    title: &str,
    comments: &[Value],
    hunks: &std::collections::HashMap<String, Vec<(u64, u64)>>,
) -> (Vec<Value>, Vec<String>) {
    let mut inline = Vec::new();
    let mut summary = Vec::new();
    for c in comments {
        let path = c["path"].as_str().unwrap_or("");
        let start = c["start_line"].as_u64().unwrap_or(1);
        let line = c["line"].as_u64().unwrap_or(start);
        let body = c["body"].as_str().unwrap_or("");
        let in_hunk = !c["whole_file"].as_bool().unwrap_or(false)
            && hunks
                .get(path)
                .is_some_and(|hs| hs.iter().any(|(a, b)| start >= *a && line <= *b));
        if in_hunk {
            let mut v =
                serde_json::json!({"path": path, "line": line, "side": "RIGHT", "body": body});
            if start < line {
                v["start_line"] = start.into();
                v["start_side"] = "RIGHT".into();
            }
            inline.push(v);
        } else {
            let at = if c["whole_file"].as_bool().unwrap_or(false) {
                path.to_string()
            } else if start == line {
                format!("{path}:{line}")
            } else {
                format!("{path}:{start}-{line}")
            };
            summary.push(format!("- **{at}** — {}", body.replace('\n', "\n  ")));
        }
    }
    let _ = title;
    (inline, summary)
}

fn gh_json(root: &Path, args: &[&str], lenient: bool) -> Result<Value, String> {
    let text = gh(root, args, lenient)?;
    serde_json::from_str(&text).map_err(|e| format!("gh {}: unexpected output ({e})", args[0]))
}

/// Only an omitted argument means the current branch's PR. Invalid explicit
/// numbers must not silently select another pull request.
pub fn parse_pr_arg(arg: &str) -> Result<Option<u64>, &'static str> {
    let arg = arg.trim();
    if arg.is_empty() {
        return Ok(None);
    }
    arg.strip_prefix('#')
        .unwrap_or(arg)
        .parse::<u64>()
        .ok()
        .filter(|n| *n > 0)
        .map(Some)
        .ok_or("expected a positive pull request number")
}

/// The PR to act on: `number` if given, else the one `gh` associates with
/// the checked-out branch.
fn resolve_pr(root: &Path, number: Option<u64>) -> Result<u64, String> {
    if let Some(n) = number {
        return Ok(n);
    }
    let v = gh_json(root, &["pr", "view", "--json", "number"], false)?;
    v["number"]
        .as_u64()
        .ok_or_else(|| "GitHub: no pull request for the current branch".to_string())
}

/// `:pr`'s worker: resolves the PR, reuses its branch's worktree if one is
/// already checked out somewhere, else creates `code-reviews/pr-<n>/` and
/// runs `gh pr checkout` inside *that* directory -- never in `main_root` --
/// then writes the `code-reviews/pr-<n>.json` record `:reviewstart` reads
/// for its base and title. Runs off the main thread (network + git).
fn prepare_pr_worktree(main_root: &Path, number: Option<u64>) -> Result<PathBuf, String> {
    let n = resolve_pr(main_root, number)?;
    let pr = gh_json(
        main_root,
        &[
            "pr",
            "view",
            &n.to_string(),
            "--json",
            "number,title,body,headRefName,baseRefName,url",
        ],
        false,
    )?;
    let head_ref = pr["headRefName"].as_str().unwrap_or("").to_string();
    if let Some(path) = crate::worktrees::worktree_for_branch(main_root, &head_ref) {
        // `gh pr checkout` can reset a branch to match the remote; running
        // it in `main_root` is exactly the mutation `:pr` promises not to
        // make, so when the main checkout is already on this branch, just
        // review it as it stands -- a worktree can't check out a branch
        // that's already checked out elsewhere anyway (Git refuses that
        // outright), so there is no dedicated worktree to switch into.
        if crate::files::identity(&path) != crate::files::identity(main_root) {
            gh(&path, &["pr", "checkout", &n.to_string()], false)?;
        }
        return Ok(path);
    }
    let slug = format!("pr-{n}");
    let path = crate::worktrees::new_worktree_path(main_root, &slug);
    crate::worktrees::ensure_detached_worktree(main_root, &path, "HEAD")?;
    gh(&path, &["pr", "checkout", &n.to_string()], false)?;
    let base_ref = pr["baseRefName"].as_str().unwrap_or("").to_string();
    // Best-effort: a missing or stale `origin/<base_ref>` just means the
    // record's `base` stays empty and `:reviewstart` falls back to its own
    // `default_base` heuristic, not a hard failure.
    let _ = crate::git_tools::run(&path, &["fetch", "origin", &base_ref]);
    let base = crate::git_tools::run(
        &path,
        &["merge-base", "HEAD", &format!("origin/{base_ref}")],
    )
    .unwrap_or_default()
    .trim()
    .to_string();
    crate::worktrees::write_record(
        main_root,
        &crate::worktrees::Record {
            version: 1,
            worktree: format!("{}/{slug}", crate::worktrees::RECORDS_DIR),
            slug,
            title: format!("PR #{n}: {}", pr["title"].as_str().unwrap_or("")),
            description: pr["body"].as_str().unwrap_or("").trim().to_string(),
            branch: head_ref,
            base,
            base_ref,
            status: "in-progress".to_string(),
            created_at: crate::review_store::now(),
            updated_at: crate::review_store::now(),
            agent: "gh".to_string(),
            notes: pr["url"].as_str().unwrap_or("").to_string(),
            ..Default::default()
        },
    )?;
    Ok(path)
}

fn login(v: &Value) -> &str {
    v["author"]["login"]
        .as_str()
        .or_else(|| v["user"]["login"].as_str())
        .unwrap_or("?")
}

/// `gh pr list --json` rows → one entry per PR; Enter opens its overview.
pub fn pr_list_entries(list: &Value) -> Vec<Entry> {
    let rows = list.as_array().map(Vec::as_slice).unwrap_or_default();
    if rows.is_empty() {
        return vec![Entry::text("No pull requests")];
    }
    rows.iter()
        .filter_map(|pr| {
            let n = pr["number"].as_u64()?;
            let mut tags = String::new();
            if pr["isDraft"].as_bool() == Some(true) {
                tags.push_str(" [draft]");
            }
            match pr["reviewDecision"].as_str() {
                Some("APPROVED") => tags.push_str(" [approved]"),
                Some("CHANGES_REQUESTED") => tags.push_str(" [changes requested]"),
                _ => {}
            }
            if let Some(state) = pr["state"].as_str().filter(|s| *s != "OPEN") {
                tags.push_str(&format!(" [{}]", state.to_lowercase()));
            }
            let mut e = Entry::text(format!(
                "#{n}  {}  · {} · {}{tags}",
                pr["title"].as_str().unwrap_or(""),
                login(pr),
                pr["headRefName"].as_str().unwrap_or(""),
            ));
            e.action = Some(serde_json::json!({ "_vaayu_gh_pr": n }));
            Some(e)
        })
        .collect()
}

/// `(passed, failed, pending)` over a `statusCheckRollup`: check runs
/// report `conclusion`, legacy commit statuses report `state`.
fn rollup_counts(rollup: &Value) -> (usize, usize, usize) {
    let mut counts = (0, 0, 0);
    for c in rollup.as_array().map(Vec::as_slice).unwrap_or_default() {
        let verdict = c["conclusion"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| c["state"].as_str())
            .unwrap_or("");
        match verdict {
            "SUCCESS" | "NEUTRAL" | "SKIPPED" => counts.0 += 1,
            "FAILURE" | "ERROR" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED"
            | "STARTUP_FAILURE" => counts.1 += 1,
            _ => counts.2 += 1,
        }
    }
    counts
}

/// `gh pr view --json` → the overview: a header, the action rows
/// (checkout / diff / threads / checks), then the description.
pub fn pr_view_entries(pr: &Value) -> Vec<Entry> {
    let n = pr["number"].as_u64().unwrap_or(0);
    let mut entries = vec![Entry::text(format!(
        "#{n} {}",
        pr["title"].as_str().unwrap_or("")
    ))];
    let mut state = pr["state"].as_str().unwrap_or("").to_lowercase();
    if pr["isDraft"].as_bool() == Some(true) {
        state.push_str(" draft");
    }
    let review = match pr["reviewDecision"].as_str() {
        Some("APPROVED") => " · approved",
        Some("CHANGES_REQUESTED") => " · changes requested",
        Some("REVIEW_REQUIRED") => " · review required",
        _ => "",
    };
    entries.push(Entry::text(format!(
        "{state} · {} · {} → {} · +{} −{} in {} file(s){review}",
        login(pr),
        pr["headRefName"].as_str().unwrap_or(""),
        pr["baseRefName"].as_str().unwrap_or(""),
        pr["additions"].as_u64().unwrap_or(0),
        pr["deletions"].as_u64().unwrap_or(0),
        pr["changedFiles"].as_u64().unwrap_or(0),
    )));
    if let Some(url) = pr["url"].as_str() {
        entries.push(Entry::text(url));
    }
    let (pass, fail, pending) = rollup_counts(&pr["statusCheckRollup"]);
    if pass + fail + pending > 0 {
        entries.push(Entry::text(format!(
            "checks: {pass} passed, {fail} failed, {pending} pending"
        )));
    }
    entries.push(Entry::text("── Actions ──"));
    for (label, key) in [
        ("Checkout this PR locally", "_vaayu_gh_checkout"),
        ("Diff", "_vaayu_gh_diff"),
        ("Review threads", "_vaayu_gh_threads"),
        ("CI checks", "_vaayu_gh_checks"),
    ] {
        let mut e = Entry::text(format!("  ▸ {label}"));
        e.action = Some(serde_json::json!({ key: n }));
        entries.push(e);
    }
    let body = pr["body"].as_str().unwrap_or("").trim();
    if !body.is_empty() {
        entries.push(Entry::text("── Description ──"));
        entries.extend(body.lines().map(|l| Entry::text(l.trim_end())));
    }
    entries
}

/// A unified diff covering many files → entries: each `diff --git`
/// header and preamble as plain text, every hunk line a location in the
/// local copy of that file (its `+`-side line, as `:gitdiff` maps them).
pub fn diff_entries(root: &Path, text: &str) -> Vec<Entry> {
    let mut entries = Vec::new();
    let mut sections: Vec<&str> = Vec::new();
    let mut start = 0;
    for (i, _) in text.match_indices("diff --git ") {
        if i == 0 || text.as_bytes()[i - 1] == b'\n' {
            if i > start {
                sections.push(&text[start..i]);
            }
            start = i;
        }
    }
    if start < text.len() {
        sections.push(&text[start..]);
    }
    for section in sections {
        let mut path: Option<PathBuf> = None;
        let mut in_hunk = false;
        let lines = crate::git_tools::diff_line_numbers(section);
        for (line, new_line) in section.lines().zip(lines) {
            if let Some(rest) = line.strip_prefix("+++ ") {
                path = rest.strip_prefix("b/").map(|p| root.join(p));
            } else if path.is_none() && line.starts_with("diff --git ") {
                // A pure rename / mode change has no `+++` line; fall
                // back to the header's own `b/` side.
                path = line.rsplit_once(" b/").map(|(_, p)| root.join(p));
            }
            in_hunk |= line.starts_with("@@ ");
            match (&path, in_hunk) {
                (Some(p), true) => entries.push(Entry::location(p.clone(), new_line, 0, line)),
                _ => entries.push(Entry::text(line)),
            }
        }
    }
    if entries.is_empty() {
        entries.push(Entry::text("Empty diff"));
    }
    entries
}

/// `(threads, comments)` over `pulls/N/comments`, plus the entries: one
/// location row per thread root, its body's remaining lines and every
/// reply indented under it (all jumping to the same line). `--paginate`
/// prints one JSON array per page back to back, so `pages` is a stream.
pub fn thread_entries(root: &Path, pages: &str) -> Result<(usize, usize, Vec<Entry>), String> {
    let mut comments = Vec::new();
    for page in serde_json::Deserializer::from_str(pages).into_iter::<Value>() {
        match page.map_err(|e| format!("gh api: unexpected output ({e})"))? {
            Value::Array(items) => comments.extend(items),
            other => comments.push(other),
        }
    }
    let mut roots: Vec<(u64, Vec<&Value>)> = Vec::new();
    for c in &comments {
        let id = c["id"].as_u64().unwrap_or(0);
        match c["in_reply_to_id"].as_u64() {
            Some(parent) if roots.iter().any(|(r, _)| *r == parent) => {
                if let Some((_, replies)) = roots.iter_mut().find(|(r, _)| *r == parent) {
                    replies.push(c);
                }
            }
            _ => roots.push((id, vec![c])),
        }
    }
    let mut entries = Vec::new();
    for (_, thread) in &roots {
        let first = thread[0];
        let file = first["path"].as_str().unwrap_or("");
        let path = root.join(file);
        // `line` is null once the commented code changed ("outdated");
        // `original_line` still says where it was.
        let (line, outdated) = match first["line"].as_u64() {
            Some(l) => (l, false),
            None => (first["original_line"].as_u64().unwrap_or(1), true),
        };
        let line0 = line.saturating_sub(1) as usize;
        for (i, c) in thread.iter().enumerate() {
            let body = c["body"].as_str().unwrap_or("").trim();
            let mut body_lines = body.lines();
            let head = body_lines.next().unwrap_or("");
            let text = if i == 0 {
                format!(
                    "{}{}: {head}",
                    if outdated { "(outdated) " } else { "" },
                    login(c)
                )
            } else {
                format!("    ↳ {}: {head}", login(c))
            };
            let mut e = Entry::location(path.clone(), line0, 0, text);
            e.detail = body.to_string();
            entries.push(e);
            let indent = if i == 0 { "    " } else { "      " };
            for rest in body_lines.filter(|l| !l.trim().is_empty()) {
                let mut e = Entry::location(path.clone(), line0, 0, format!("{indent}{rest}"));
                e.no_path_prefix = true;
                entries.push(e);
            }
        }
    }
    if entries.is_empty() {
        entries.push(Entry::text("No review comments"));
    }
    Ok((roots.len(), comments.len(), entries))
}

/// Sort rank and icon for a `gh pr checks` bucket: failures first.
fn bucket(b: &str) -> (u8, &'static str) {
    match b {
        "fail" => (0, "✗"),
        "pending" => (1, "●"),
        "cancel" => (2, "⊘"),
        "pass" => (3, "✓"),
        _ => (4, "−"),
    }
}

/// `gh pr checks --json` → one row per check, failing ones first; Enter
/// on a GitHub Actions check opens its log.
pub fn check_entries(checks: &Value) -> Vec<Entry> {
    let mut rows: Vec<&Value> = checks
        .as_array()
        .map(|a| a.iter().collect())
        .unwrap_or_default();
    if rows.is_empty() {
        return vec![Entry::text("No checks reported")];
    }
    rows.sort_by_key(|c| bucket(c["bucket"].as_str().unwrap_or("")).0);
    rows.into_iter()
        .map(|c| {
            let b = c["bucket"].as_str().unwrap_or("");
            let name = c["name"].as_str().unwrap_or("");
            let label = match c["workflow"]
                .as_str()
                .filter(|w| !w.is_empty() && *w != name)
            {
                Some(w) => format!("{w} / {name}"),
                None => name.to_string(),
            };
            let desc = c["description"].as_str().unwrap_or("");
            let mut e = Entry::text(if desc.is_empty() {
                format!("{} {label}", bucket(b).1)
            } else {
                format!("{} {label}  ({desc})", bucket(b).1)
            });
            e.action = Some(serde_json::json!({ "_vaayu_gh_log": {
                "link": c["link"].as_str().unwrap_or(""),
                "name": label,
                "failed": b == "fail",
            }}));
            e
        })
        .collect()
}

/// The Actions job id in a check's link
/// (`https://github.com/o/r/actions/runs/<run>/job/<job>`).
pub fn job_id(link: &str) -> Option<&str> {
    let (_, rest) = link.split_once("/actions/runs/")?;
    let (_, job) = rest.split_once("/job/")?;
    let job = job.split(['/', '?', '#']).next()?;
    (!job.is_empty() && job.bytes().all(|b| b.is_ascii_digit())).then_some(job)
}

/// `gh run view --log` lines (`job<TAB>step<TAB><timestamp> text`) →
/// entries: a header row whenever the step changes, then each line with
/// its job name and timestamp dropped. Returns the index of the first
/// line mentioning an error too, for the cursor to start on.
pub fn log_entries(text: &str) -> (Vec<Entry>, Option<usize>) {
    let mut entries = Vec::new();
    let mut step = String::new();
    let mut first_error = None;
    for raw in text.lines() {
        let raw = raw.trim_start_matches('\u{feff}');
        let mut fields = raw.splitn(3, '\t');
        let (line, this_step) = match (fields.next(), fields.next(), fields.next()) {
            (Some(_job), Some(s), Some(rest)) => (strip_timestamp(rest), s),
            _ => (raw, step.as_str()),
        };
        if this_step != step {
            step = this_step.to_string();
            entries.push(Entry::text(format!("── {step} ──")));
        }
        let line = line.trim_start_matches('\u{feff}');
        if first_error.is_none() && line.to_lowercase().contains("error") {
            first_error = Some(entries.len());
        }
        entries.push(Entry::text(line));
    }
    if entries.is_empty() {
        entries.push(Entry::text("Empty log"));
    }
    (entries, first_error)
}

/// Drops a leading `2026-01-02T03:04:05.1234567Z ` timestamp.
fn strip_timestamp(s: &str) -> &str {
    match s.split_once(' ') {
        Some((ts, rest)) if ts.ends_with('Z') && ts.len() >= 20 && ts.as_bytes()[4] == b'-' => rest,
        _ => s,
    }
}

/// `gh issue list --json` rows → one entry per issue; Enter shows it.
pub fn issue_list_entries(list: &Value) -> Vec<Entry> {
    let rows = list.as_array().map(Vec::as_slice).unwrap_or_default();
    if rows.is_empty() {
        return vec![Entry::text("No issues")];
    }
    rows.iter()
        .filter_map(|issue| {
            let n = issue["number"].as_u64()?;
            let labels: Vec<&str> = issue["labels"]
                .as_array()
                .map(|a| a.iter().filter_map(|l| l["name"].as_str()).collect())
                .unwrap_or_default();
            let labels = if labels.is_empty() {
                String::new()
            } else {
                format!(" [{}]", labels.join(", "))
            };
            let mut e = Entry::text(format!(
                "#{n}  {}  · {}{labels}",
                issue["title"].as_str().unwrap_or(""),
                login(issue),
            ));
            e.action = Some(serde_json::json!({ "_vaayu_gh_issue": n }));
            Some(e)
        })
        .collect()
}

/// `gh pr list` / `gh issue list` accept `open|closed|merged|all`;
/// anything else (including empty) means open.
fn list_state(arg: &str) -> &'static str {
    match arg.trim() {
        "closed" => "closed",
        "merged" => "merged",
        "all" => "all",
        _ => "open",
    }
}

/// `:prs`' filters: a bare leading word is the state (open|closed|merged|
/// all, like `:ghprs`'s own argument); any `key:value` token after it maps
/// onto one of `gh pr list`'s own flags, so the same vocabulary `gh`
/// documents works here (`author:`, `label:`, `assignee:`, `base:`,
/// `search:"..."`, `draft:true`), rather than a bespoke filter language.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PrFilter {
    pub state: String,
    pub author: Option<String>,
    pub label: Option<String>,
    pub assignee: Option<String>,
    pub base: Option<String>,
    pub search: Option<String>,
    pub draft: bool,
}

/// Splits `arg` on whitespace, keeping a `"..."`-quoted value (so
/// `search:"fix crash"` is one token) together.
fn split_filter_tokens(arg: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for c in arg.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

pub fn parse_pr_filter(arg: &str) -> PrFilter {
    let mut f = PrFilter {
        state: "open".to_string(),
        ..Default::default()
    };
    for tok in split_filter_tokens(arg) {
        match tok.split_once(':') {
            Some(("author", v)) => f.author = Some(v.to_string()),
            Some(("label", v)) => f.label = Some(v.to_string()),
            Some(("assignee", v)) => f.assignee = Some(v.to_string()),
            Some(("base", v)) => f.base = Some(v.to_string()),
            Some(("search", v)) => f.search = Some(v.to_string()),
            Some(("state", v)) => f.state = list_state(v).to_string(),
            Some(("draft", v)) => f.draft = v == "true",
            _ => f.state = list_state(&tok).to_string(),
        }
    }
    f
}

impl PrFilter {
    fn gh_args(&self) -> Vec<String> {
        let mut a: Vec<String> = [
            "pr",
            "list",
            "--state",
            &self.state,
            "--limit",
            "100",
            "--json",
            "number,title,author,headRefName,isDraft,state,reviewDecision",
        ]
        .into_iter()
        .map(str::to_string)
        .collect();
        for (flag, value) in [
            ("--author", &self.author),
            ("--label", &self.label),
            ("--assignee", &self.assignee),
            ("--base", &self.base),
            ("--search", &self.search),
        ] {
            if let Some(v) = value {
                a.push(flag.to_string());
                a.push(v.clone());
            }
        }
        if self.draft {
            a.push("--draft".to_string());
        }
        a
    }

    /// How the filter reads back as `:prs` arguments -- the list's title,
    /// and the prefill for its "Refine filters…" row.
    pub fn to_arg_string(&self) -> String {
        let mut parts = vec![self.state.clone()];
        for (key, value) in [
            ("author", &self.author),
            ("label", &self.label),
            ("assignee", &self.assignee),
            ("base", &self.base),
        ] {
            if let Some(v) = value {
                parts.push(format!("{key}:{v}"));
            }
        }
        if let Some(v) = &self.search {
            parts.push(format!("search:\"{v}\""));
        }
        if self.draft {
            parts.push("draft:true".to_string());
        }
        parts.join(" ")
    }
}

/// `:prs` rows -- the same fields as `pr_list_entries`, but Enter switches
/// into (creating if needed) a worktree and reviews the PR there, rather
/// than showing its read-only overview.
pub fn pr_review_entries(list: &Value) -> Vec<Entry> {
    let mut entries = pr_list_entries(list);
    for e in &mut entries {
        if let Some(n) = e
            .action
            .take()
            .and_then(|a| a.get("_vaayu_gh_pr").and_then(Value::as_u64))
        {
            e.action = Some(serde_json::json!({ "_vaayu_pr_review": n }));
        }
    }
    entries
}

impl Editor {
    /// Reads may replace earlier reads. A checkout must retain its completion
    /// receiver so buffers are refreshed after the working tree changes.
    fn gh_spawn(
        &mut self,
        busy: &str,
        job: impl FnOnce(PathBuf) -> GhDone + Send + 'static,
    ) -> bool {
        if self.gh_task.as_ref().is_some_and(|task| task.checkout) {
            self.set_message(
                "GitHub checkout in progress — wait before starting another GitHub operation",
            );
            return false;
        }
        let root = self.project_root.clone();
        let (tx, rx) = mpsc::channel();
        self.gh_task = Some(GhTask {
            receiver: rx,
            checkout: false,
            ready: None,
        });
        self.set_message(busy.to_string());
        std::thread::spawn(move || {
            let _ = tx.send(job(root));
        });
        true
    }

    /// `:ghprs [open|closed|merged|all]`: the repository's pull requests.
    pub fn gh_pr_list(&mut self, arg: &str) {
        let state = list_state(arg);
        self.gh_spawn("Reading pull requests…", move |root| {
            show(
                gh_json(
                    &root,
                    &[
                        "pr",
                        "list",
                        "--state",
                        state,
                        "--limit",
                        "100",
                        "--json",
                        "number,title,author,headRefName,isDraft,state,reviewDecision",
                    ],
                    false,
                )
                .map(|v| {
                    let entries = pr_list_entries(&v);
                    Results::new(
                        format!("GitHub pull requests ({state}) — Enter opens one"),
                        entries,
                    )
                }),
            )
        });
    }

    /// `:prs [state] [key:value ...]`: pull requests filtered the way `gh
    /// pr list` itself understands (`author:`, `label:`, `assignee:`,
    /// `base:`, `search:"..."`, `draft:true`, plus a bare `open`/`closed`/
    /// `merged`/`all`); Enter reviews one in its own worktree. The first
    /// row reopens the command line with the current filters to edit.
    pub fn gh_prs_review(&mut self, arg: &str) {
        let filter = parse_pr_filter(arg);
        let shown = filter.to_arg_string();
        self.gh_spawn("Reading pull requests…", move |root| {
            let args = filter.gh_args();
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            show(gh_json(&root, &args, false).map(|v| {
                let mut entries = vec![{
                    let mut e = Entry::text("✎ Refine filters…");
                    e.action =
                        Some(serde_json::json!({"_vaayu_prefill_ex": format!(":prs {shown} ")}));
                    e
                }];
                entries.extend(pr_review_entries(&v));
                Results::new(
                    format!("GitHub pull requests — {shown} — Enter reviews one"),
                    entries,
                )
            }))
        });
    }

    /// `:pr [N]`: ensures a worktree for PR `N` (default: the current
    /// branch's PR) exists -- the first time, by running `gh pr checkout`
    /// inside a freshly created worktree rather than the current one, so
    /// nothing about the repository's current state changes -- then
    /// switches into it and opens the review screen (files changed,
    /// comments, `:reviewsplit`, `:reviewcommits`, same as `:worktrees`).
    pub fn pr_review(&mut self, number: Option<u64>) {
        if self.gh_task.as_ref().is_some_and(|t| t.checkout) {
            self.set_message("A checkout is already in progress — wait before starting another");
            return;
        }
        let main_root = self.project_root.clone();
        let (tx, rx) = mpsc::channel();
        self.gh_task = Some(GhTask {
            receiver: rx,
            checkout: true,
            ready: None,
        });
        self.progress
            .begin("gh", "gh", "Preparing a PR worktree", None);
        self.set_message(match number {
            Some(n) => format!("Preparing a worktree for PR #{n}…"),
            None => "Preparing a worktree for the current branch's PR…".to_string(),
        });
        std::thread::spawn(move || {
            let _ = tx.send(GhDone::WorktreeReady(prepare_pr_worktree(
                &main_root, number,
            )));
        });
    }

    /// `:ghpr [N]`: PR N's (default: the current branch's) overview.
    pub fn gh_pr_view(&mut self, number: Option<u64>) {
        self.gh_spawn("Reading pull request…", move |root| {
            show((|| -> Result<Results, String> {
                let n = resolve_pr(&root, number)?;
                let v = gh_json(
                    &root,
                    &[
                        "pr",
                        "view",
                        &n.to_string(),
                        "--json",
                        "number,title,state,isDraft,author,headRefName,baseRefName,url,\
                         additions,deletions,changedFiles,reviewDecision,body,statusCheckRollup",
                    ],
                    false,
                )?;
                Ok(Results::new(format!("GitHub PR #{n}"), pr_view_entries(&v)))
            })())
        });
    }

    /// `:ghdiff [N]`: the PR's diff, each hunk line jumping into the local
    /// copy of its file (exact once the PR is checked out).
    pub fn gh_pr_diff(&mut self, number: Option<u64>) {
        self.gh_spawn("Reading pull request diff…", move |root| {
            show((|| -> Result<Results, String> {
                let n = resolve_pr(&root, number)?;
                let text = gh(
                    &root,
                    &["pr", "diff", &n.to_string(), "--color", "never"],
                    false,
                )?;
                Ok(Results::new(
                    format!("GitHub PR #{n} diff"),
                    diff_entries(&root, &text),
                ))
            })())
        });
    }

    /// `:ghthreads [N]`: the PR's review comments grouped into threads,
    /// each jumping to the commented line.
    pub fn gh_pr_threads(&mut self, number: Option<u64>) {
        self.gh_spawn("Reading review threads…", move |root| {
            show((|| -> Result<Results, String> {
                let n = resolve_pr(&root, number)?;
                let pages = gh(
                    &root,
                    &[
                        "api",
                        "--paginate",
                        &format!("repos/{{owner}}/{{repo}}/pulls/{n}/comments?per_page=100"),
                    ],
                    false,
                )?;
                let (threads, comments, entries) = thread_entries(&root, &pages)?;
                Ok(Results::new(
                    format!("GitHub PR #{n} review threads — {threads} thread(s), {comments} comment(s)"),
                    entries,
                ))
            })())
        });
    }

    /// `:reviewpublish [N]`: prepares the active review's open comments as a
    /// GitHub review on the PR and lists what goes inline and what goes in
    /// the summary. Nothing is posted until Enter on the first row.
    pub fn review_publish(&mut self, number: Option<u64>) {
        let (title, comments) = match self.review_publish_payload() {
            Ok(x) => x,
            Err(e) => return self.set_message(e.to_string()),
        };
        if comments.is_empty() {
            return self.set_message("No open comments to publish");
        }
        let store_root = self.reviews.root.clone();
        self.gh_spawn("Preparing the GitHub review…", move |root| {
            show((|| -> Result<Results, String> {
                let n = resolve_pr(&root, number)?;
                let pr = gh_json(&root, &["pr", "view", &n.to_string(), "--json", "number,title,headRefOid,url"], false)?;
                let diff = gh(&root, &["pr", "diff", &n.to_string(), "--color", "never"], false)?;
                let head = pr["headRefOid"].as_str().unwrap_or("").to_string();
                let local = Command::new("git")
                    .args(["rev-parse", "HEAD"])
                    .current_dir(&store_root)
                    .output()
                    .ok()
                    .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                    .unwrap_or_default();
                let (inline, summary) = plan_publish(&title, &comments, &diff_hunks(&diff));
                let mut body = format!("Review: {title}");
                if !summary.is_empty() {
                    body.push_str("\n\nComments outside this pull request's diff:\n");
                    body.push_str(&summary.join("\n"));
                }
                let payload = serde_json::json!({"commit_id": head, "body": body, "comments": inline});
                let mut entries = Vec::new();
                let mut go = Entry::text(format!(
                    "▶ Enter: post as a pending review on PR #{n} ({} inline, {} in the summary) — you submit it on GitHub",
                    inline.len(),
                    summary.len()
                ));
                go.action = Some(serde_json::json!({"_vaayu_review_publish": {"pr": n, "payload": payload}}));
                go.detail = serde_json::to_string_pretty(&payload).unwrap_or_default();
                entries.push(go);
                if !local.is_empty() && !head.is_empty() && local != head {
                    entries.push(Entry::text(format!(
                        "⚠ Local HEAD {} is not the PR head {} — line numbers may not match",
                        &local[..local.len().min(10)],
                        &head[..head.len().min(10)]
                    )));
                }
                for c in &inline {
                    let mut e = Entry::location(
                        store_root.join(c["path"].as_str().unwrap_or("")),
                        c["line"].as_u64().unwrap_or(1).saturating_sub(1) as usize,
                        0,
                        format!("inline   {}", c["body"].as_str().unwrap_or("").lines().next().unwrap_or("")),
                    );
                    e.detail = c["body"].as_str().unwrap_or("").to_string();
                    entries.push(e);
                }
                for s in &summary {
                    entries.push(Entry::text(format!("summary  {s}")));
                }
                Ok(Results::new(
                    format!("Publish \"{title}\" to PR #{n}: {} — Enter on the first row posts, q cancels", pr["title"].as_str().unwrap_or("")),
                    entries,
                ))
            })())
        });
    }

    /// Enter on the publish row: posts the pending review.
    pub fn review_publish_post(&mut self, v: &Value) {
        let n = v["pr"].as_u64().unwrap_or(0);
        let payload = serde_json::to_vec(&v["payload"]).unwrap_or_default();
        if self.gh_task.as_ref().is_some_and(|t| t.checkout) {
            return self.set_message("GitHub checkout in progress — wait before posting");
        }
        let root = self.project_root.clone();
        let (tx, rx) = mpsc::channel();
        self.gh_task = Some(GhTask {
            receiver: rx,
            checkout: false,
            ready: None,
        });
        self.progress.begin("gh", "gh", "Posting the review", None);
        self.set_message(format!("Posting the review to PR #{n}…"));
        std::thread::spawn(move || {
            let r = gh_input(
                &root,
                &["api", "-X", "POST", &format!("repos/{{owner}}/{{repo}}/pulls/{n}/reviews"), "--input", "-"],
                &payload,
            )
            .map(|out| {
                let v: Value = serde_json::from_str(&out).unwrap_or(Value::Null);
                let url = v["html_url"].as_str().unwrap_or("").to_string();
                (
                    format!("Pending review created on PR #{n} — submit it on GitHub (link copied: {url})"),
                    url,
                )
            });
            let _ = tx.send(GhDone::Posted(r));
        });
    }

    /// `:reviewimport [N]`: a PR's review threads as a new local review.
    pub fn review_import(&mut self, number: Option<u64>) {
        let (tx, rx) = mpsc::channel();
        if self.gh_task.as_ref().is_some_and(|t| t.checkout) {
            return self.set_message("GitHub checkout in progress — wait before importing");
        }
        let root = self.project_root.clone();
        self.gh_task = Some(GhTask {
            receiver: rx,
            checkout: false,
            ready: None,
        });
        self.progress
            .begin("gh", "gh", "Importing review threads", None);
        self.set_message("Importing the pull request's review threads…");
        std::thread::spawn(move || {
            let r = (|| -> Result<(u64, String, Vec<Value>), String> {
                let n = resolve_pr(&root, number)?;
                let pr = gh_json(
                    &root,
                    &["pr", "view", &n.to_string(), "--json", "title"],
                    false,
                )?;
                let pages = gh(
                    &root,
                    &[
                        "api",
                        "--paginate",
                        &format!("repos/{{owner}}/{{repo}}/pulls/{n}/comments?per_page=100"),
                    ],
                    false,
                )?;
                let mut comments = Vec::new();
                for page in serde_json::Deserializer::from_str(&pages).into_iter::<Value>() {
                    match page.map_err(|e| format!("gh api: unexpected output ({e})"))? {
                        Value::Array(items) => comments.extend(items),
                        other => comments.push(other),
                    }
                }
                Ok((n, pr["title"].as_str().unwrap_or("").to_string(), comments))
            })();
            let _ = tx.send(GhDone::Imported(r));
        });
    }

    fn finish_review_import(&mut self, n: u64, title: &str, comments: &[Value]) {
        use crate::review_store as rs;
        let mut roots: Vec<(u64, Vec<&Value>)> = Vec::new();
        for c in comments {
            let id = c["id"].as_u64().unwrap_or(0);
            match c["in_reply_to_id"].as_u64() {
                Some(p) if roots.iter().any(|(r, _)| *r == p) => {
                    roots.iter_mut().find(|(r, _)| *r == p).unwrap().1.push(c);
                }
                _ => roots.push((id, vec![c])),
            }
        }
        if roots.is_empty() {
            return self.set_message(format!("PR #{n} has no review comments to import"));
        }
        let review_title = format!("PR #{n}: {title}");
        if let Err(e) = self.reviews.create(&review_title, None) {
            return self.set_message(format!("Could not create the review: {e}"));
        }
        let mut ops = Vec::new();
        for (_, thread) in &roots {
            let first = thread[0];
            let file = std::path::PathBuf::from(first["path"].as_str().unwrap_or(""));
            let outdated = first["line"].is_null();
            let line = first["line"].as_u64().or(first["original_line"].as_u64());
            let start_line = first["start_line"]
                .as_u64()
                .or(first["original_start_line"].as_u64())
                .or(line);
            let whole_file = line.is_none();
            let end = line.unwrap_or(1).saturating_sub(1) as usize;
            let start = start_line.unwrap_or(1).saturating_sub(1).min(end as u64) as usize;
            let lines: Vec<String> = std::fs::read_to_string(self.reviews.abs(&file))
                .map(|t| t.lines().map(str::to_string).collect())
                .unwrap_or_default();
            let (anchor, before, after) = if whole_file || lines.is_empty() {
                (String::new(), Vec::new(), Vec::new())
            } else {
                rs::capture(&lines, start, end)
            };
            let at = |c: &Value| c["created_at"].as_str().unwrap_or("").to_string();
            let replies = thread[1..]
                .iter()
                .map(|c| rs::Reply {
                    id: rs::new_id(),
                    author: login(c).to_string(),
                    agent: false,
                    text: c["body"].as_str().unwrap_or("").to_string(),
                    created_at: at(c),
                    suggest_resolve: false,
                })
                .collect();
            ops.push(rs::Op::Create(Box::new(rs::Comment {
                id: rs::new_id(),
                seq: 0,
                file,
                start,
                end,
                whole_file,
                anchor,
                before,
                after,
                text: first["body"].as_str().unwrap_or("").to_string(),
                status: rs::Status::Open,
                state: if outdated {
                    rs::AnchorState::Stale
                } else {
                    rs::AnchorState::Ok
                },
                author: login(first).to_string(),
                created_at: at(first),
                updated_at: at(first),
                replies,
            })));
        }
        let count = ops.len();
        match self.reviews.apply_batch(ops) {
            Ok(_) => {
                self.review_ui.live.clear();
                self.comments_results();
                self.set_message(format!(
                    "Imported {count} thread(s) from PR #{n} into review \"{review_title}\""
                ));
            }
            Err(e) => self.set_message(format!("Import failed: {e}")),
        }
    }

    /// `:ghchecks [N]`: the PR's CI checks, failing first.
    pub fn gh_pr_checks(&mut self, number: Option<u64>) {
        self.gh_spawn("Reading CI checks…", move |root| {
            show((|| -> Result<Results, String> {
                let n = resolve_pr(&root, number)?;
                let v = gh_json(
                    &root,
                    &[
                        "pr",
                        "checks",
                        &n.to_string(),
                        "--json",
                        "name,state,bucket,link,workflow,description",
                    ],
                    true,
                )?;
                Ok(Results::new(
                    format!("GitHub PR #{n} checks — Enter opens a log"),
                    check_entries(&v),
                ))
            })())
        });
    }

    /// Enter on a check: its GitHub Actions job log (only the failed
    /// steps for a failed job, falling back to the whole log).
    pub fn gh_check_log(&mut self, v: &Value) {
        let link = v["link"].as_str().unwrap_or("").to_string();
        let name = v["name"].as_str().unwrap_or("check").to_string();
        let failed = v["failed"].as_bool().unwrap_or(false);
        let Some(job) = job_id(&link).map(str::to_string) else {
            self.set_message(if link.is_empty() {
                format!("{name}: no details link")
            } else {
                format!("{name} isn't a GitHub Actions job; details: {link}")
            });
            return;
        };
        self.gh_spawn("Reading CI log…", move |root| {
            show((|| -> Result<Results, String> {
                let mut text = String::new();
                if failed {
                    text = gh(
                        &root,
                        &["run", "view", "--job", &job, "--log-failed"],
                        false,
                    )?;
                }
                if text.trim().is_empty() {
                    text = gh(&root, &["run", "view", "--job", &job, "--log"], false)?;
                }
                let (entries, first_error) = log_entries(&text);
                let mut r = Results::new(
                    format!(
                        "CI log — {name}{}",
                        if failed { " (failed steps)" } else { "" }
                    ),
                    entries,
                );
                r.cursor = first_error.unwrap_or(0);
                Ok(r)
            })())
        });
    }

    /// `:ghissues [open|closed|all]`: the repository's issues.
    pub fn gh_issue_list(&mut self, arg: &str) {
        let state = match list_state(arg) {
            "merged" => "closed",
            s => s,
        };
        self.gh_spawn("Reading issues…", move |root| {
            show(
                gh_json(
                    &root,
                    &[
                        "issue",
                        "list",
                        "--state",
                        state,
                        "--limit",
                        "100",
                        "--json",
                        "number,title,author,labels",
                    ],
                    false,
                )
                .map(|v| {
                    Results::new(
                        format!("GitHub issues ({state}) — Enter shows one"),
                        issue_list_entries(&v),
                    )
                }),
            )
        });
    }

    /// Enter on an issue: `gh issue view N --comments` as text.
    pub fn gh_issue_view(&mut self, n: u64) {
        self.gh_spawn("Reading issue…", move |root| {
            show(
                gh(
                    &root,
                    &["issue", "view", &n.to_string(), "--comments"],
                    false,
                )
                .map(|text| {
                    Results::new(
                        format!("GitHub issue #{n}"),
                        text.lines().map(Entry::text).collect(),
                    )
                }),
            )
        });
    }

    /// `:ghcheckout N`: `gh pr checkout N`, refused while any buffer has
    /// unsaved edits (the same guard as `:gitbranch`'s checkout).
    pub fn gh_pr_checkout(&mut self, number: Option<u64>) {
        let Some(n) = number else {
            self.set_message("Usage: :ghcheckout <number>");
            return;
        };
        if self.buffers.iter().any(|b| b.is_modified()) {
            self.set_message("Save all buffers before checking out another branch");
            return;
        }
        if self.gh_spawn(&format!("Checking out PR #{n}…"), move |root| {
            GhDone::CheckedOut(
                gh(&root, &["pr", "checkout", &n.to_string()], false)
                    .map(|_| format!("Checked out PR #{n}")),
            )
        }) {
            self.gh_task.as_mut().unwrap().checkout = true;
        }
    }

    pub fn poll_gh_task(&mut self) -> bool {
        let busy = self.mode != crate::mode::Mode::Normal
            || !self.pending.is_empty()
            || self.window_prefix
            || self.macro_recording.is_some()
            || self.active_file_tree()
            || self.active_outline()
            || self.active_review_toc()
            || self.float.as_ref().is_some_and(|f| f.focused);
        let Some(task) = self.gh_task.as_mut() else {
            return false;
        };
        if task.ready.is_some() && busy {
            return false;
        }
        let Some(done) = task.ready.take().or_else(|| task.receiver.try_recv().ok()) else {
            return false;
        };
        if matches!(done, GhDone::Show(Ok(_))) && busy {
            task.ready = Some(done);
            self.progress.finish("gh", true);
            self.set_message("GitHub results ready — Ctrl-Q to view");
            return true;
        }
        self.gh_task = None;
        match done {
            GhDone::Show(Ok(r)) => {
                self.progress.finish("gh", true);
                let title = r.title.clone();
                self.show_results(*r);
                self.set_message(title);
            }
            GhDone::Show(Err(e)) => {
                self.progress.finish("gh", false);
                self.set_message(e);
            }
            GhDone::Posted(result) => {
                self.progress.finish("gh", result.is_ok());
                match result {
                    Ok((msg, url)) => {
                        if !url.is_empty() {
                            self.registers.set(Some('+'), url, false);
                        }
                        self.set_message(msg);
                    }
                    Err(e) => self.set_message(format!("Not posted: {e}")),
                }
            }
            GhDone::Imported(result) => {
                self.progress.finish("gh", result.is_ok());
                match result {
                    Ok((n, title, comments)) => self.finish_review_import(n, &title, &comments),
                    Err(e) => self.set_message(e),
                }
            }
            GhDone::CheckedOut(result) => {
                self.progress.finish("gh", result.is_ok());
                match result {
                    Ok(label) => {
                        self.reload_after_checkout(&label);
                        self.update_git_background();
                    }
                    Err(e) => self.set_message(e),
                }
            }
            GhDone::WorktreeReady(result) => {
                self.progress.finish("gh", result.is_ok());
                match result {
                    Ok(path) => self.open_worktree_review(&path),
                    Err(e) => self.set_message(e),
                }
            }
        }
        true
    }

    /// Ctrl-Q explicitly opens a deferred result without disturbing other
    /// result lists while command input, selections, or overlays are active.
    pub fn open_ready_gh_results(&mut self) -> bool {
        let ready = self.gh_task.as_mut().and_then(|task| task.ready.take());
        let Some(GhDone::Show(Ok(r))) = ready else {
            return false;
        };
        self.gh_task = None;
        self.flush_pending_jk();
        let title = r.title.clone();
        self.show_results(*r);
        self.set_message(title);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pr_filter_parses_state_and_key_value_tokens_with_quoted_search() {
        let f = parse_pr_filter(r#"closed author:ann label:bug search:"fix crash" draft:true"#);
        assert_eq!(f.state, "closed");
        assert_eq!(f.author, Some("ann".to_string()));
        assert_eq!(f.label, Some("bug".to_string()));
        assert_eq!(f.search, Some("fix crash".to_string()));
        assert!(f.draft);
        assert_eq!(f.assignee, None);
    }

    #[test]
    fn pr_filter_defaults_to_open_and_round_trips_through_arg_string() {
        let f = parse_pr_filter("");
        assert_eq!(f.state, "open");
        assert_eq!(f.to_arg_string(), "open");
        let f = parse_pr_filter("base:main assignee:bob");
        assert_eq!(f.to_arg_string(), "open assignee:bob base:main");
    }

    #[test]
    fn pr_filter_gh_args_include_every_set_flag() {
        let f = parse_pr_filter("all author:ann base:main search:\"x y\" draft:true");
        let args = f.gh_args();
        assert!(args.contains(&"--author".to_string()));
        assert!(args.contains(&"ann".to_string()));
        assert!(args.contains(&"--base".to_string()));
        assert!(args.contains(&"--search".to_string()));
        assert!(args.contains(&"x y".to_string()));
        assert!(args.contains(&"--draft".to_string()));
        assert_eq!(args[3], "all");
    }

    #[test]
    fn pr_review_entries_swap_the_overview_action_for_the_review_one() {
        let v = json!([{"number": 7, "title": "Fix", "author": {"login": "ann"},
            "headRefName": "fix", "isDraft": false, "state": "OPEN", "reviewDecision": ""}]);
        let e = pr_review_entries(&v);
        assert_eq!(e[0].action, Some(json!({"_vaayu_pr_review": 7})));
    }

    #[test]
    fn publish_puts_only_lines_inside_one_hunk_inline() {
        let diff = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,3 +1,4 @@\n a\n+b\n c\n d\n@@ -20,2 +21,3 @@\n x\n+y\n z\n--- a/gone.rs\n+++ /dev/null\n@@ -1 +0,0 @@\n-x\n";
        let hunks = diff_hunks(diff);
        assert_eq!(hunks["src/a.rs"], vec![(1, 4), (21, 23)]);
        assert!(!hunks.contains_key("gone.rs"));
        let comments = vec![
            json!({"path": "src/a.rs", "start_line": 2, "line": 2, "body": "one line", "whole_file": false}),
            json!({"path": "src/a.rs", "start_line": 3, "line": 22, "body": "spans hunks", "whole_file": false}),
            json!({"path": "src/a.rs", "start_line": 21, "line": 23, "body": "range", "whole_file": false}),
            json!({"path": "src/b.rs", "start_line": 1, "line": 1, "body": "not in diff", "whole_file": false}),
            json!({"path": "src/a.rs", "start_line": 1, "line": 1, "body": "file", "whole_file": true}),
        ];
        let (inline, summary) = plan_publish("T", &comments, &hunks);
        assert_eq!(inline.len(), 2);
        assert_eq!(
            inline[0],
            json!({"path": "src/a.rs", "line": 2, "side": "RIGHT", "body": "one line"})
        );
        assert_eq!(inline[1]["start_line"], 21);
        assert_eq!(summary.len(), 3);
        assert!(summary[0].contains("src/a.rs:3-22"));
        assert!(summary[2].starts_with("- **src/a.rs**"));
    }

    #[test]
    fn classify_error_names_the_three_expected_failures() {
        assert_eq!(
            classify_error(
                "pr",
                "To get started with GitHub CLI, please run:  gh auth login\n"
            ),
            NO_AUTH
        );
        assert_eq!(
            classify_error(
                "pr",
                "HTTP 401: Bad credentials (https://api.github.com/graphql)"
            ),
            NO_AUTH
        );
        assert_eq!(classify_error("pr", "no git remotes found\n"), NO_REMOTE);
        assert_eq!(
            classify_error("pr", "\nGraphQL: Could not resolve to a PullRequest\nmore"),
            "gh pr: GraphQL: Could not resolve to a PullRequest"
        );
        assert_eq!(classify_error("api", ""), "gh api: failed");
        assert_eq!(
            classify_error("pr", "HTTP 502: upstream temporarily unavailable"),
            "gh pr: HTTP 502: upstream temporarily unavailable"
        );
        assert_eq!(
            classify_error("pr", "no pull requests found for branch \"main\""),
            NO_PR
        );
    }

    #[test]
    fn parse_pr_arg_accepts_bare_and_hash_numbers() {
        assert_eq!(parse_pr_arg("12"), Ok(Some(12)));
        assert_eq!(parse_pr_arg(" #7 "), Ok(Some(7)));
        assert_eq!(parse_pr_arg(""), Ok(None));
        for invalid in ["abc", "0", "-1", "##7", "7 8", "18446744073709551616"] {
            assert!(parse_pr_arg(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn pr_list_rows_carry_number_title_author_branch_and_tags() {
        let v = json!([
            {"number": 12, "title": "Add X", "author": {"login": "ann"},
             "headRefName": "add-x", "isDraft": true, "state": "OPEN",
             "reviewDecision": "APPROVED"},
            {"number": 9, "title": "Old", "author": {"login": "bob"},
             "headRefName": "old", "isDraft": false, "state": "MERGED",
             "reviewDecision": ""}
        ]);
        let e = pr_list_entries(&v);
        assert_eq!(e[0].text, "#12  Add X  · ann · add-x [draft] [approved]");
        assert_eq!(e[0].action, Some(json!({"_vaayu_gh_pr": 12})));
        assert_eq!(e[1].text, "#9  Old  · bob · old [merged]");
        assert_eq!(pr_list_entries(&json!([]))[0].text, "No pull requests");
    }

    #[test]
    fn pr_view_has_header_summary_actions_and_body() {
        let v = json!({
            "number": 5, "title": "Fix", "state": "OPEN", "isDraft": false,
            "author": {"login": "ann"}, "headRefName": "fix", "baseRefName": "main",
            "url": "https://github.com/o/r/pull/5", "additions": 3, "deletions": 1,
            "changedFiles": 2, "reviewDecision": "CHANGES_REQUESTED",
            "body": "Line one\nLine two",
            "statusCheckRollup": [
                {"conclusion": "SUCCESS"}, {"conclusion": "FAILURE"},
                {"conclusion": "", "status": "IN_PROGRESS"}, {"state": "SUCCESS"}
            ]
        });
        let e = pr_view_entries(&v);
        let texts: Vec<&str> = e.iter().map(|e| e.text.as_str()).collect();
        assert_eq!(texts[0], "#5 Fix");
        assert_eq!(
            texts[1],
            "open · ann · fix → main · +3 −1 in 2 file(s) · changes requested"
        );
        assert_eq!(texts[3], "checks: 2 passed, 1 failed, 1 pending");
        let checkout = e.iter().find(|e| e.text.contains("Checkout")).unwrap();
        assert_eq!(checkout.action, Some(json!({"_vaayu_gh_checkout": 5})));
        assert!(e
            .iter()
            .any(|e| e.action == Some(json!({"_vaayu_gh_threads": 5}))));
        assert_eq!(texts.last(), Some(&"Line two"));
    }

    #[test]
    fn diff_entries_map_hunk_lines_of_each_file_to_local_locations() {
        let root = Path::new("/p");
        let text = "diff --git a/a.rs b/a.rs\nindex 1..2 100644\n--- a/a.rs\n+++ b/a.rs\n\
                    @@ -1,2 +1,2 @@\n one\n-two\n+TWO\n\
                    diff --git a/b.rs b/b.rs\nnew file mode 100644\n--- /dev/null\n+++ b/b.rs\n\
                    @@ -0,0 +5,1 @@\n+new\n";
        let e = diff_entries(root, text);
        assert_eq!(e.len(), 14);
        assert!(e[0].path.is_none() && e[3].path.is_none());
        assert_eq!(e[4].path.as_deref(), Some(Path::new("/p/a.rs")));
        let at = |i: usize| (e[i].path.clone().unwrap(), e[i].line);
        assert_eq!(at(5), (PathBuf::from("/p/a.rs"), 0));
        assert_eq!(at(7), (PathBuf::from("/p/a.rs"), 1));
        // The second file's preamble is text again; its hunk is b.rs.
        assert!(e[8].path.is_none() && e[11].path.is_none());
        assert_eq!(at(13), (PathBuf::from("/p/b.rs"), 4));
        assert_eq!(e[13].text, "+new");
        assert_eq!(diff_entries(root, "")[0].text, "Empty diff");
    }

    #[test]
    fn thread_entries_group_replies_under_their_root_across_pages() {
        let root = Path::new("/p");
        let pages = r#"[
            {"id": 1, "path": "src/a.rs", "line": 10, "user": {"login": "ann"},
             "body": "Rename this?\nIt reads oddly."},
            {"id": 2, "path": "src/b.rs", "line": null, "original_line": 3,
             "user": {"login": "bob"}, "body": "nit"}
        ][
            {"id": 3, "in_reply_to_id": 1, "path": "src/a.rs", "line": 10,
             "user": {"login": "cy"}, "body": "Done"}
        ]"#;
        let (threads, comments, e) = thread_entries(root, pages).unwrap();
        assert_eq!((threads, comments), (2, 3));
        let texts: Vec<&str> = e.iter().map(|e| e.text.as_str()).collect();
        assert_eq!(
            texts,
            vec![
                "ann: Rename this?",
                "    It reads oddly.",
                "    ↳ cy: Done",
                "(outdated) bob: nit"
            ]
        );
        assert!(e[..3]
            .iter()
            .all(|e| e.path.as_deref() == Some(Path::new("/p/src/a.rs")) && e.line == 9));
        assert_eq!(
            (e[3].line, e[3].path.clone()),
            (2, Some(PathBuf::from("/p/src/b.rs")))
        );
        assert_eq!(e[0].detail, "Rename this?\nIt reads oddly.");
        assert_eq!(
            thread_entries(root, "[]").unwrap().2[0].text,
            "No review comments"
        );
        assert!(thread_entries(root, "{oops").is_err());
    }

    #[test]
    fn check_entries_put_failures_first_and_link_their_logs() {
        let v = json!([
            {"name": "lint", "bucket": "pass", "workflow": "CI", "link": "L1", "description": ""},
            {"name": "test", "bucket": "fail", "workflow": "CI", "link": "L2", "description": "1 failed"},
            {"name": "deploy", "bucket": "pending", "workflow": "", "link": "", "description": ""}
        ]);
        let e = check_entries(&v);
        let texts: Vec<&str> = e.iter().map(|e| e.text.as_str()).collect();
        assert_eq!(
            texts,
            vec!["✗ CI / test  (1 failed)", "● deploy", "✓ CI / lint"]
        );
        assert_eq!(
            e[0].action,
            Some(json!({"_vaayu_gh_log": {"link": "L2", "name": "CI / test", "failed": true}}))
        );
        assert_eq!(check_entries(&json!([]))[0].text, "No checks reported");
    }

    #[test]
    fn job_id_reads_actions_links_only() {
        assert_eq!(
            job_id("https://github.com/o/r/actions/runs/123/job/456"),
            Some("456")
        );
        assert_eq!(
            job_id("https://github.com/o/r/actions/runs/123/job/456?pr=1"),
            Some("456")
        );
        assert_eq!(job_id("https://github.com/o/r/actions/runs/123"), None);
        assert_eq!(job_id("https://ci.example.com/build/9"), None);
    }

    #[test]
    fn log_entries_drop_job_and_timestamp_and_head_each_step() {
        let text = "\u{feff}test\tSet up job\t2026-01-02T03:04:05.1234567Z Starting\n\
                    test\tRun tests\t2026-01-02T03:04:06.0000000Z running 2 tests\n\
                    test\tRun tests\t2026-01-02T03:04:07.0000000Z error[E0308]: mismatched types\n";
        let (e, first_error) = log_entries(text);
        let texts: Vec<&str> = e.iter().map(|e| e.text.as_str()).collect();
        assert_eq!(
            texts,
            vec![
                "── Set up job ──",
                "Starting",
                "── Run tests ──",
                "running 2 tests",
                "error[E0308]: mismatched types"
            ]
        );
        assert_eq!(first_error, Some(4));
        assert_eq!(log_entries("").0[0].text, "Empty log");
    }

    #[test]
    fn issue_rows_show_labels() {
        let v = json!([{"number": 3, "title": "Crash", "author": {"login": "ann"},
                        "labels": [{"name": "bug"}, {"name": "p1"}]}]);
        let e = issue_list_entries(&v);
        assert_eq!(e[0].text, "#3  Crash  · ann [bug, p1]");
        assert_eq!(e[0].action, Some(json!({"_vaayu_gh_issue": 3})));
    }
}
