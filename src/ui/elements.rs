/// Row elements: every element renders exactly one value (or nothing).
///
/// An element = a selector (looked up in the registry) plus optional config
/// (style, prefix/suffix, state texts). Extractors are pure functions from
/// [`RepoContext`] to [`TriState`]; all presentation lives in config.
use ratatui::text::Span;

use crate::config::ElementDef;
use crate::discovery::{self, AheadBehind, DirtyStatus, RepoEntry};
use crate::ui::theme::Theme;

/// The three states any selector can be in for a repo row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TriState {
    /// Worker hasn't reported yet.
    Loading,
    /// Known-absent (no upstream, clean, non-git).
    Empty,
    /// The natural value (branch name, count, upstream name).
    Value(String),
}

/// Everything an extractor needs to compute a row element's state.
pub struct RepoContext<'a> {
    pub repo: &'a RepoEntry,
    pub strip_prefix: bool,
    pub base_prefixes: &'a [String],
}

type Extractor = fn(&RepoContext) -> TriState;

/// The selector registry. Unknown selectors render nothing.
pub fn extractor(selector: &str) -> Option<Extractor> {
    Some(match selector {
        "name" => name,
        "path" => path,
        "branch" => branch,
        "upstream" => upstream,
        "ahead" => ahead,
        "behind" => behind,
        "even" => even,
        "staged" => staged,
        "modified" => modified,
        "untracked" => untracked,
        "conflict" => conflict,
        "stash" => stash,
        _ => return None,
    })
}

/// Render one element to styled spans: extract → pick state text → wrap in
/// prefix/suffix → style. Empty state text compacts the element away.
pub fn render_element(def: &ElementDef, ctx: &RepoContext, theme: &Theme) -> Vec<Span<'static>> {
    let Some(extract) = extractor(def.selector()) else {
        return Vec::new();
    };
    let text = match extract(ctx) {
        TriState::Loading => def.loading_value().unwrap_or("").to_string(),
        TriState::Empty => def.empty_value().unwrap_or("").to_string(),
        TriState::Value(natural) => def.value().map(str::to_string).unwrap_or(natural),
    };
    if text.is_empty() {
        return Vec::new();
    }
    let style = theme.style(def.style_key());
    let mut spans = Vec::new();
    if let Some(prefix) = def.prefix().filter(|p| !p.is_empty()) {
        spans.push(Span::styled(prefix.to_string(), style));
    }
    spans.push(Span::styled(text, style));
    if let Some(suffix) = def.suffix().filter(|s| !s.is_empty()) {
        spans.push(Span::styled(suffix.to_string(), style));
    }
    spans
}

// ── Extractors ───────────────────────────────────────────────────────

/// Discovery-known: never Loading.
fn name(ctx: &RepoContext) -> TriState {
    let name = &ctx.repo.display_name;
    TriState::Value(if ctx.strip_prefix {
        discovery::strip_display_prefix(name, ctx.base_prefixes)
    } else {
        name.clone()
    })
}

/// Discovery-known: never Loading.
fn path(ctx: &RepoContext) -> TriState {
    match ctx.repo.destination.work_dir() {
        Some(p) => TriState::Value(p.display().to_string()),
        None => TriState::Empty,
    }
}

fn branch(ctx: &RepoContext) -> TriState {
    if !ctx.repo.destination.supports_git() {
        return TriState::Empty;
    }
    if !ctx.repo.status_loaded {
        return TriState::Loading;
    }
    match &ctx.repo.branch {
        Some(b) => TriState::Value(b.clone()),
        None => TriState::Empty,
    }
}

fn upstream(ctx: &RepoContext) -> TriState {
    if !ctx.repo.destination.supports_git() {
        return TriState::Empty;
    }
    if !ctx.repo.remote_loaded {
        return TriState::Loading;
    }
    match &ctx.repo.upstream {
        Some(u) => TriState::Value(u.clone()),
        None => TriState::Empty,
    }
}

fn ahead(ctx: &RepoContext) -> TriState {
    count(ctx, |ab| ab.ahead)
}

fn behind(ctx: &RepoContext) -> TriState {
    count(ctx, |ab| ab.behind)
}

fn count(ctx: &RepoContext, pick: fn(&AheadBehind) -> i32) -> TriState {
    if !ctx.repo.destination.supports_git() {
        return TriState::Empty;
    }
    if !ctx.repo.remote_loaded {
        return TriState::Loading;
    }
    // No upstream: counts are meaningless (never conflate with "even").
    if ctx.repo.upstream.is_none() {
        return TriState::Empty;
    }
    match ctx.repo.ahead_behind {
        Some(ab) if pick(&ab) > 0 => TriState::Value(pick(&ab).to_string()),
        _ => TriState::Empty,
    }
}

/// Boolean: present only when the repo has an upstream and is even with it.
fn even(ctx: &RepoContext) -> TriState {
    if !ctx.repo.destination.supports_git() {
        return TriState::Empty;
    }
    if !ctx.repo.remote_loaded {
        return TriState::Loading;
    }
    let is_even = ctx.repo.upstream.is_some()
        && ctx.repo.ahead_behind
            == Some(AheadBehind {
                ahead: 0,
                behind: 0,
            });
    boolean(is_even)
}

fn staged(ctx: &RepoContext) -> TriState {
    dirty_flag(ctx, |d| d.staged)
}

fn modified(ctx: &RepoContext) -> TriState {
    dirty_flag(ctx, |d| d.modified)
}

fn untracked(ctx: &RepoContext) -> TriState {
    dirty_flag(ctx, |d| d.untracked)
}

fn conflict(ctx: &RepoContext) -> TriState {
    dirty_flag(ctx, |d| d.conflicts)
}

fn dirty_flag(ctx: &RepoContext, flag: fn(&DirtyStatus) -> bool) -> TriState {
    if !ctx.repo.destination.supports_git() {
        return TriState::Empty;
    }
    if !ctx.repo.status_loaded {
        return TriState::Loading;
    }
    boolean(flag(&ctx.repo.dirty))
}

fn stash(ctx: &RepoContext) -> TriState {
    if !ctx.repo.destination.supports_git() {
        return TriState::Empty;
    }
    if !ctx.repo.status_loaded {
        return TriState::Loading;
    }
    match ctx.repo.stash_count {
        Some(n) if n > 0 => TriState::Value(n.to_string()),
        _ => TriState::Empty,
    }
}

/// Boolean selectors have no natural value — their glyph comes from config
/// (`value = "..."`). An unconfigured present state compacts away.
fn boolean(present: bool) -> TriState {
    if present {
        TriState::Value(String::new())
    } else {
        TriState::Empty
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ElementConfig;
    use crate::discovery::Destination;
    use std::path::PathBuf;

    fn repo(is_git: bool) -> RepoEntry {
        RepoEntry {
            display_name: "code/portal".into(),
            destination: Destination::Dir {
                path: PathBuf::from("/home/user/code/portal"),
                is_git,
            },
            branch: None,
            upstream: None,
            ahead_behind: None,
            dirty: DirtyStatus::default(),
            stash_count: None,
            status_loaded: false,
            remote_loaded: false,
        }
    }

    fn ctx(repo: &RepoEntry) -> RepoContext<'_> {
        ctx_with_prefixes(repo, &[])
    }

    fn ctx_with_prefixes<'a>(repo: &'a RepoEntry, prefixes: &'a [String]) -> RepoContext<'a> {
        RepoContext {
            repo,
            strip_prefix: true,
            base_prefixes: prefixes,
        }
    }

    fn loaded_git_repo() -> RepoEntry {
        let mut r = repo(true);
        r.branch = Some("main".into());
        r.upstream = Some("origin/main".into());
        r.ahead_behind = Some(AheadBehind {
            ahead: 0,
            behind: 0,
        });
        r.status_loaded = true;
        r.remote_loaded = true;
        r
    }

    // ── tri-state basics ─────────────────────────────────────────────

    #[test]
    fn name_is_never_loading() {
        let r = repo(false);
        let prefixes = vec!["code/".to_string()];
        assert_eq!(
            name(&ctx_with_prefixes(&r, &prefixes)),
            TriState::Value("portal".into())
        );
        // No matching prefix: name renders in full.
        assert_eq!(name(&ctx(&r)), TriState::Value("code/portal".into()));
    }

    #[test]
    fn worker_selectors_load_until_status_arrives() {
        let r = repo(true);
        assert_eq!(branch(&ctx(&r)), TriState::Loading);
        assert_eq!(upstream(&ctx(&r)), TriState::Loading);
        assert_eq!(ahead(&ctx(&r)), TriState::Loading);
        assert_eq!(staged(&ctx(&r)), TriState::Loading);
        assert_eq!(stash(&ctx(&r)), TriState::Loading);
    }

    #[test]
    fn non_git_is_empty_never_loading() {
        let r = repo(false);
        assert_eq!(branch(&ctx(&r)), TriState::Empty);
        assert_eq!(upstream(&ctx(&r)), TriState::Empty);
        assert_eq!(ahead(&ctx(&r)), TriState::Empty);
        assert_eq!(staged(&ctx(&r)), TriState::Empty);
        assert_eq!(stash(&ctx(&r)), TriState::Empty);
    }

    #[test]
    fn no_upstream_is_empty_not_even() {
        let mut r = loaded_git_repo();
        r.upstream = None;
        r.ahead_behind = Some(AheadBehind {
            ahead: 0,
            behind: 0,
        });
        assert_eq!(even(&ctx(&r)), TriState::Empty);
        assert_eq!(ahead(&ctx(&r)), TriState::Empty);
        assert_eq!(behind(&ctx(&r)), TriState::Empty);
        assert_eq!(upstream(&ctx(&r)), TriState::Empty);
    }

    #[test]
    fn even_only_with_upstream_and_zero_counts() {
        let r = loaded_git_repo();
        assert_eq!(even(&ctx(&r)), TriState::Value(String::new()));

        let mut r2 = loaded_git_repo();
        r2.ahead_behind = Some(AheadBehind {
            ahead: 1,
            behind: 0,
        });
        assert_eq!(even(&ctx(&r2)), TriState::Empty);
        assert_eq!(ahead(&ctx(&r2)), TriState::Value("1".into()));
    }

    #[test]
    fn counts_render_natural_value() {
        let mut r = loaded_git_repo();
        r.ahead_behind = Some(AheadBehind {
            ahead: 4,
            behind: 2,
        });
        assert_eq!(ahead(&ctx(&r)), TriState::Value("4".into()));
        assert_eq!(behind(&ctx(&r)), TriState::Value("2".into()));
    }

    #[test]
    fn dirty_flags_are_booleans() {
        let mut r = loaded_git_repo();
        r.dirty = DirtyStatus {
            staged: true,
            modified: false,
            untracked: true,
            conflicts: false,
        };
        assert_eq!(staged(&ctx(&r)), TriState::Value(String::new()));
        assert_eq!(modified(&ctx(&r)), TriState::Empty);
        assert_eq!(untracked(&ctx(&r)), TriState::Value(String::new()));
        assert_eq!(conflict(&ctx(&r)), TriState::Empty);
    }

    #[test]
    fn stash_renders_count() {
        let mut r = loaded_git_repo();
        r.stash_count = Some(3);
        assert_eq!(stash(&ctx(&r)), TriState::Value("3".into()));
        r.stash_count = None;
        assert_eq!(stash(&ctx(&r)), TriState::Empty);
    }

    // ── render pipeline ──────────────────────────────────────────────

    fn full(selector: &str) -> ElementDef {
        ElementDef::Full(Box::new(ElementConfig {
            selector: selector.into(),
            style: None,
            prefix: None,
            suffix: None,
            value: None,
            empty_value: None,
            loading_value: None,
        }))
    }

    fn text_of(spans: &[Span]) -> String {
        spans.iter().map(|s| s.content.as_ref()).collect()
    }

    #[test]
    fn renders_natural_value() {
        let r = loaded_git_repo();
        let spans = render_element(&full("branch"), &ctx(&r), &Theme::default());
        assert_eq!(text_of(&spans), "main");
    }

    #[test]
    fn prefix_suffix_wrap_value() {
        let ElementDef::Full(mut c) = full("ahead") else {
            unreachable!()
        };
        c.prefix = Some("↑".into());
        c.suffix = Some(" commits".into());
        let mut r = loaded_git_repo();
        r.ahead_behind = Some(AheadBehind {
            ahead: 4,
            behind: 0,
        });
        let spans = render_element(&ElementDef::Full(c), &ctx(&r), &Theme::default());
        assert_eq!(text_of(&spans), "↑4 commits");
    }

    #[test]
    fn loading_value_renders_while_loading() {
        let ElementDef::Full(mut c) = full("branch") else {
            unreachable!()
        };
        c.loading_value = Some("...".into());
        let r = repo(true);
        let spans = render_element(&ElementDef::Full(c), &ctx(&r), &Theme::default());
        assert_eq!(text_of(&spans), "...");
    }

    #[test]
    fn empty_value_renders_when_empty() {
        let ElementDef::Full(mut c) = full("upstream") else {
            unreachable!()
        };
        c.value = Some(String::new());
        c.empty_value = Some("no upstream".into());
        let mut r = loaded_git_repo();
        r.upstream = None;
        let spans = render_element(&ElementDef::Full(c), &ctx(&r), &Theme::default());
        assert_eq!(text_of(&spans), "no upstream");
    }

    #[test]
    fn empty_value_never_renders_before_data_exists() {
        // The startup-flash guard: Empty's text must not appear while Loading.
        let ElementDef::Full(mut c) = full("upstream") else {
            unreachable!()
        };
        c.empty_value = Some("no upstream".into());
        let r = repo(true); // not loaded yet
        let spans = render_element(&ElementDef::Full(c), &ctx(&r), &Theme::default());
        assert!(spans.is_empty());
    }

    #[test]
    fn empty_string_value_compacts_away() {
        let ElementDef::Full(mut c) = full("upstream") else {
            unreachable!()
        };
        c.value = Some(String::new());
        let r = loaded_git_repo();
        let spans = render_element(&ElementDef::Full(c), &ctx(&r), &Theme::default());
        assert!(spans.is_empty());
    }

    #[test]
    fn boolean_glyph_comes_from_config() {
        let ElementDef::Full(mut c) = full("even") else {
            unreachable!()
        };
        c.value = Some("—".into());
        let r = loaded_git_repo();
        let spans = render_element(&ElementDef::Full(c), &ctx(&r), &Theme::default());
        assert_eq!(text_of(&spans), "—");

        // Unconfigured boolean: present state compacts away.
        let spans = render_element(&full("even"), &ctx(&r), &Theme::default());
        assert!(spans.is_empty());
    }

    #[test]
    fn unknown_selector_renders_nothing() {
        let r = loaded_git_repo();
        let spans = render_element(&full("bogus"), &ctx(&r), &Theme::default());
        assert!(spans.is_empty());
    }

    #[test]
    fn shorthand_uses_selector_as_style_key() {
        let def = ElementDef::Shorthand("stash".into());
        assert_eq!(def.selector(), "stash");
        assert_eq!(def.style_key(), "stash");
        assert_eq!(def.prefix(), None);
    }
}
