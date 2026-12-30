//! Views that ship with Portal, embedded in the binary.

pub(crate) struct Builtin {
    pub(crate) name: &'static str,
    pub(crate) contents: &'static str,
}

/// The view files behind the bundled views. A view file of the same name
/// replaces one.
pub(crate) const BUILTIN_VIEWS: [Builtin; 9] = [
    Builtin {
        name: "dirs",
        contents: include_str!("dirs.toml"),
    },
    Builtin {
        name: "file-system",
        contents: include_str!("file-system.toml"),
    },
    Builtin {
        name: "git-repos",
        contents: include_str!("git-repos.toml"),
    },
    Builtin {
        name: "git-worktrees",
        contents: include_str!("git-worktrees.toml"),
    },
    Builtin {
        name: "git-branches",
        contents: include_str!("git-branches.toml"),
    },
    Builtin {
        name: "git-commits",
        contents: include_str!("git-commits.toml"),
    },
    Builtin {
        name: "npm-global",
        contents: include_str!("npm-global.toml"),
    },
    Builtin {
        name: "brew",
        contents: include_str!("brew.toml"),
    },
    Builtin {
        name: "ssh",
        contents: include_str!("ssh.toml"),
    },
];

/// The view file behind a bundled view.
pub(crate) fn builtin_view(name: &str) -> Option<&'static str> {
    let view = BUILTIN_VIEWS.iter().find(|view| view.name == name)?;
    Some(view.contents)
}

#[cfg(test)]
mod tests;
