# Configuration

How to change views, keys, and looks without editing what ships with Portal.

## Customizing views

To change a view without editing its file, say only what differs. In
`config.toml`:

```toml
[views.git-repos.vars]
roots = ["~/src"]

[views.git-repos.actions]
lazygit = false             # remove an action and its keys

[views.git-repos.actions.pull]
help = "Fast-forward"       # change one setting of an action

[views.git-repos.keybindings]
"g" = "fetch"               # add a key
"P" = false                 # turn one off here
```

Each `[views.NAME]` table is laid over the view of that name when its file is
read. One that matches no view is neither used nor checked, so check the
spelling if a change seems to do nothing.

- Tables merge key by key. Other values, including lists (such as
  `table.columns`) and scripts, are replaced whole.
- `false` removes an action, a sort, `default_action`, `default_sort`, or
  `details`, and turns off a view's `startup_single_match_action`. Removing an
  action or a sort the view doesn't have is an error. A removed action also
  leaves any list that `default_action` or a key holds, and takes the default or
  the key with it if it was the last there.
- A key set to `false` does nothing: in a view's `keybindings`, in that view,
  even if it is bound globally; in the global `[keybindings]`, anywhere a view
  doesn't bind it. A key of a removed action is only no longer the view's, so a
  global binding of it applies.
- A tweak can set the vars a view declares or inherits, and can't add one.
- `hidden = true` leaves a view out of the view picker and `--list-views`, and
  `hidden = false` puts a hidden one back. To hide a built-in, set it in
  `config.toml`:

  ```toml
  [views.npm-global]
  hidden = true
  ```

The view file applies first, then `config.toml`. For a view that
[`extends` another](writing-views.md#basing-a-view-on-another), the other view
comes beneath both: its file, its `[views.NAME]` table, this view's file, and
then this view's table. `extends` itself goes only in a view file.

A [sort](writing-views.md#sorting) orders by one of `field`, `score`, or `vars`, and since tables
merge, setting a second one is an error. To change which one a sort has, remove
it with `false` and add a sort under another name, naming that in `default_sort`
if it was the default.

## Keybindings

Press `?` in the TUI for a few lines on getting around, with the keys in effect,
and `a` for [everything there is to do](actions.md#actions) and its keys.

Every action shown there works from it, except moving, which only
[scrolls](using-portal.md#popups-that-scroll) the help where it doesn't fit, so scrolling
leaves it open: a key for one closes it and does that, `Enter` for the default
action included. `Esc`, `Ctrl+C`, and `?` close it. Keys for anything not
shown do nothing, even a key bound straight to the default action.

There are two levels, with the same syntax. A view's `[keybindings]`, or
`[views.NAME.keybindings]` in `config.toml`, apply only while it is on screen
and take precedence over the global `[keybindings]`, which belong in
`config.toml`. A global key can name a built-in action such as
`quit` or an action of the view on screen, or hold an action of its own, written
as in a view's [actions](actions.md#actions). A view key can do the same.
`false` in place of any of these turns a key off: in a view, a global key
too.

A key can also list names, and the first action that
[applies](actions.md#when-an-action-applies) runs; a built-in one always does:

```toml
[keybindings]
"<Enter>" = ["into", "edit"]
```

In a view each name must be a built-in action or one of the view's. A global list
skips the names the view on screen doesn't have. The short help and the hints
along the bottom don't show a key for a built-in action that is in a list.

The global keys Portal ships with are in
[`config/defaults.toml`](../config/defaults.toml). Yours add to them or replace
them:

```toml
[keybindings]
"L" = "reload"                                 # a built-in action
"m" = { run = "nvim .", mode = "foreground" }  # an action of your own
"t" = false                                    # turn a key off
```

Key notation: a character (`j`, `q`, `[`) or a name in angle brackets (`<Enter>`,
`<Esc>`, `<Left>`, `<Right>`, `<Up>`, `<Down>`, `<Backspace>`, `<Tab>`,
`<Space>`). `C-` adds Ctrl and `A-` adds Alt, as in `<C-u>` and `<A-x>`, and
`S-` adds Shift to a name. Terminals don't deliver every combination: many send
`Ctrl+I` as `Tab` and `Ctrl+M` as `Enter`, some need a setting to send Alt, and
only some can tell `<S-Enter>` from `<Enter>`, or `<S-Space>` from `<Space>`.

While you're typing a filter or search query, characters are text. In the
filter prompt, a key bound to `clear` or `clear_filter` still works if it isn't a
character, such as `<Esc>` or `<C-u>`, and [some keys
move](using-portal.md#searching-and-filtering) through the list. In the search prompt, `Esc`
cancels the prompt and restores the active search, while `Enter` commits it. The
pickers have fixed keys: `Esc` or `Ctrl+C` closes them, `Tab`/`Shift+Tab` cycles tabs
when there are tabs, and [these move](using-portal.md#popups-that-scroll).

## Theme

A theme says how Portal looks: a style for each *class*. A view doesn't pick
colors. It gives an element a class, as in `{ selector = "behind", class =
"error" }`, and whichever theme is in use says what `error` looks like. Every
theme styles the same classes, so every theme works with every view. These are
all there are, and any other written in a theme or a view is an error:

| Class | What it styles |
|---|---|
| `current`, `header`, `title`, `border`, `search` | The row under the cursor (in the list and in pickers), the table header, the title, borders, and search matches |
| `popup`, `status` | The help popup's border, and the status bar and its prompts |
| `body` | The whole screen. Unset, it is your terminal's own colors |
| `muted`, `accent` | Quiet and standout text; `muted` also styles the key hints, and `accent` the mark beside a selected row |
| `success`, `info`, `warning`, `error`, `critical` | What a value means, from good to bad |

Press `t` to choose a theme. The picker shows each theme's label, with
`default` first, shows each as you move through the list, and narrows by label
or theme name as you type. `Enter` keeps it and saves its name as `theme` in
`~/.config/portal/config.toml` (keeping the file's comments and layout), and
`Esc` goes back to the one you had. `--theme NAME` uses a theme by name for one
run without changing the config; while it is in use, the picker marks it
`from --theme`:

```toml
theme = "catppuccin-mocha"
```

`default` uses only your terminal's named colors, so it follows your terminal's
palette and works anywhere. The `catppuccin-latte`, `catppuccin-frappe`,
`catppuccin-macchiato`, and `catppuccin-mocha` themes ship too. They use hex
colors. When the terminal advertises 24-bit color (`COLORTERM=truecolor` or
`24bit`), as modern terminals including Terminal.app on macOS 26 and later do,
they are shown as written; elsewhere, including older Terminal.app, each hex
color is rounded to the nearest fixed 256-color palette entry (16–255, the color
cube and grayscale ramp) so the colors stay close. They also paint the screen's
background, which `body = ""` turns off.

A theme is a `[themes.NAME]` table with a `label` to show in the picker and a
`classes` table of `class = "style"` (the label falls back to the name, and a
blank label counts as unset). A style
is `"fg on bg modifiers"`: colors are names like `red` or `lightblue`, hex like
`#ff0000`, or 256-color numbers, and the modifiers are `bold`, `dim`, `italic`,
`underline`, `reversed`, `crossed_out`, `hidden`, `slow_blink`, and
`rapid_blink`. A class a theme leaves out is styled
the way the `default` theme styles it, and an empty style leaves a class
unstyled. A style has at most one color of its own and one after `on`.

A theme can also have a `palette` of its own color names, which its styles use:

```toml
[themes.mine]
label = "Mine"

[themes.mine.classes]
current = "base on mauve bold"
error = "red"
body = "text on base"

[themes.mine.palette]
base = "#1e1e2e"
mauve = "#cba6f7"
red = "#f38ba8"
text = "#cdd6f4"
```

Themes can be in `config.toml`, or in files in `~/.config/portal/themes/` that
hold any number of them. A theme with the name of one that ships with Portal, or
of one defined earlier, changes it instead of replacing it. This makes
`[themes.catppuccin-mocha.classes]` with `critical = "red bold underline"` in
your config a small tweak. A tweak sets `label` the same way. The built-in themes
are in [`config/themes/`](../config/themes/).

## Frame

The title bar, the top line, says what the view is, with the sort in use on the
right, or nothing there when unsorted. A view sets its own words with `label`,
and a sort with its own `label`. Without one, the name is shown. A view can also
set a [`title`](writing-views.md#the-title), which only the title bar uses and
which can say what it was opened with:

```toml
label = "Repositories"
```

`border` in
`~/.config/portal/config.toml` changes the frame for every view, and a view
changes its own in its `[table]`:

```toml
border = "rounded"          # "full", "rounded", "top" (the default) or "none"

[views.git-repos.table]
border = "none"
```

A view with no rows to show keeps its title and column headers, and says why
where the rows would be: it is loading, its listing failed or was stopped,
`Nothing matches "text"` the filter, or there is nothing to list. A view says
what that last one means with `empty`, in plain text:

```toml
empty = "Everything is up to date"
```

It never stands in for the others, so a list that failed or was filtered isn't
taken for good news. Without it, or with a blank one, Portal says
`No items found for view 'brew'.`
