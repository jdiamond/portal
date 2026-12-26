//! The commands actions and details run: their text and targets for rows, and
//! running them in the foreground.

use std::path::{Path, PathBuf};

use anyhow::Result;

use crate::expr::Scope;
use crate::item::{FieldValue, Item};
use crate::keymap::{CommandConfig, Refresh};
use crate::process::{self, Foreground};
use crate::view::{Invalidation, View};
use crate::workers;

/// An action's command for one row, with what it makes stale in another view.
pub(crate) type RowCommand = (workers::ActionTarget, Option<Invalidation>);

/// A foreground action waiting for the terminal: its command for each row, to
/// run in turn with the TUI suspended.
pub(crate) struct PendingSpawn {
    pub rows: Vec<RowCommand>,
    pub refresh: Refresh,
    pub foreground_pause: bool,
}

/// What running a foreground action left to do once back in the TUI.
pub(crate) struct Ran {
    pub refresh: Refresh,
    /// The rows whose command was started.
    pub ids: Vec<String>,
    /// What those made stale in another view.
    pub invalidation: Option<Invalidation>,
    /// How many rows were left when `Ctrl+C` stopped them.
    pub interrupted: Option<usize>,
    /// Whether to wait for `Enter` before going back to the TUI.
    pub foreground_pause: bool,
    /// What went wrong: the name of the item, and the message.
    pub errors: Vec<(String, String)>,
}

/// An action's command for each of a view's rows.
pub(crate) struct RowCommands {
    pub rows: Vec<RowCommand>,
    /// Whether a row has no command and was left out.
    pub left_out: bool,
    /// What couldn't be worked out: the name of the item, and the message.
    pub errors: Vec<(String, String)>,
}

/// Work out an action's command for each of these rows.
pub(crate) fn row_commands(view: &View, action: &CommandConfig, indices: &[usize]) -> RowCommands {
    let mut rows = Vec::new();
    let mut errors = Vec::new();
    let mut left_out = false;
    for &index in indices {
        let Some(item) = view.items.get(index) else {
            continue;
        };
        let name = item.display_name().to_string();
        let invalidation = invalidation(view, action, item).unwrap_or_else(|error| {
            errors.push((name.clone(), error));
            None
        });
        match interpolate_command(&action.run, item) {
            Ok(command) => {
                let target = workers::ActionTarget {
                    id: item.id.clone(),
                    env: view.env(),
                    item_id: item_target(item).to_string(),
                    item_name: name,
                    command,
                    cwd: item_path(item),
                };
                rows.push((target, invalidation));
            }
            Err(error) => {
                errors.push((name, error.to_string()));
                left_out = true;
            }
        }
    }
    RowCommands {
        rows,
        left_out,
        errors,
    }
}

/// What an action on `item` makes stale in another view, if it says so.
fn invalidation(
    view: &View,
    action: &CommandConfig,
    item: &Item,
) -> Result<Option<Invalidation>, String> {
    let Some(invalidates) = &action.invalidates else {
        return Ok(None);
    };
    let Some(item_ids) = &invalidates.item else {
        return Ok(Some(Invalidation {
            view: invalidates.view.clone(),
            items: None,
        }));
    };
    let args = view.current_args();
    let ids = item_ids
        .evaluate_ids(&Scope {
            item: Some(item),
            view: &view.config.name,
            vars: &view.config.vars,
            args: &args,
        })
        .map_err(|message| format!("invalidates.item: {message}"))?;
    Ok(Some(Invalidation {
        view: invalidates.view.clone(),
        items: Some(ids),
    }))
}

/// Run a foreground action's commands one row after another, on the
/// terminal Portal has left. A failure is noted and the rest still run;
/// `Ctrl+C` stops them all.
pub(crate) fn run_rows(spawn: PendingSpawn, foreground: &Foreground) -> Ran {
    let mut ran = Ran {
        refresh: spawn.refresh,
        ids: Vec::new(),
        invalidation: None,
        interrupted: None,
        foreground_pause: false,
        errors: Vec::new(),
    };
    let total = spawn.rows.len();
    for (row, (target, invalidation)) in spawn.rows.into_iter().enumerate() {
        // Pressed between one command and the next.
        if foreground.interrupted() {
            ran.interrupted = Some(total - row);
            break;
        }
        let mut command = shell_command(
            &target.command,
            &target.item_id,
            &target.item_name,
            target.cwd.as_deref(),
        );
        command.envs(target.env.iter().map(|(name, value)| (name, value)));
        let status = command.status();
        // One that couldn't be started has changed nothing.
        if status.is_ok() {
            ran.ids.push(target.id);
            ran.invalidation = merge(ran.invalidation.take(), invalidation);
        }
        let stopped = status
            .as_ref()
            .is_ok_and(|status| process::ended_by_interrupt(*status));
        if stopped || foreground.interrupted() {
            ran.interrupted = Some(total - row - 1);
            break;
        }
        match status {
            // Leaving a pager early is no failure of what fed it.
            Ok(status) if !status.success() && !process::ended_by_broken_pipe(status) => {
                let message = format!("exited with {status}");
                ran.errors.push((target.item_name, message));
            }
            Err(error) => ran.errors.push((target.item_name, error.to_string())),
            Ok(_) => {}
        }
    }
    // Not after `Ctrl+C`: they asked to get out.
    ran.foreground_pause = spawn.foreground_pause && ran.interrupted.is_none();
    ran
}

/// Join what several items of one action make stale: the rows of the same view,
/// or all of it.
pub(crate) fn merge(
    so_far: Option<Invalidation>,
    more: Option<Invalidation>,
) -> Option<Invalidation> {
    match (so_far, more) {
        (None, other) | (other, None) => other,
        (Some(mut first), Some(second)) => {
            first.items = match (first.items, second.items) {
                (Some(mut ids), Some(more)) => {
                    for id in more {
                        if !ids.contains(&id) {
                            ids.push(id);
                        }
                    }
                    Some(ids)
                }
                _ => None,
            };
            Some(first)
        }
    }
}

/// Start the view's details command for each of these items. Returns the items
/// whose command could not be built.
pub(crate) fn spawn_details(view: &mut View, indices: Vec<usize>) -> Vec<(String, String)> {
    let mut errors = Vec::new();
    let config = view.config.clone();
    let (Some(details), Some(tx)) = (&config.details, view.status_tx.clone()) else {
        return errors;
    };
    let env = view.env();
    let mut targets = Vec::new();
    for index in indices {
        let Some(item) = view.items.get_mut(index) else {
            continue;
        };
        match interpolate_command(&details.command, item) {
            Ok(command) => {
                view.stale.remove(&item.id);
                view.details_running.insert(item.id.clone());
                targets.push(workers::DetailsTarget {
                    env: env.clone(),
                    item_id: item.id.clone(),
                    command,
                    cwd: item_path(item),
                });
            }
            Err(error) => {
                view.stale.remove(&item.id);
                errors.push((item.display_name().to_string(), error.to_string()));
                view.operation_failed();
            }
        }
    }
    if !targets.is_empty() {
        view.operation_started();
    }
    workers::spawn_details_workers(targets, tx, workers::DETAILS_CONCURRENCY);
    errors
}

fn item_path(item: &Item) -> Option<PathBuf> {
    item.text("path").map(PathBuf::from)
}

fn item_target(item: &Item) -> &str {
    item.text("path").unwrap_or(&item.id)
}

fn interpolate_command(command: &str, item: &Item) -> Result<String> {
    let mut expanded = String::new();
    let mut remaining = command;
    while let Some(open) = remaining.find("{{") {
        let (prefix, rest) = remaining.split_at(open);
        expanded.push_str(prefix);
        let placeholder = &rest[2..];
        let Some(close) = placeholder.find("}}") else {
            anyhow::bail!("unclosed item field placeholder");
        };
        let field = placeholder[..close].trim();
        if field.is_empty() {
            anyhow::bail!("item field placeholder cannot be empty");
        }
        let value = if field == "id" && item.field(field).is_none() {
            item.id.clone()
        } else {
            template_value(field, item.field(field))?
        };
        expanded.push_str(&shell_quote(&value));
        remaining = &placeholder[close + 2..];
    }
    if remaining.contains("}}") {
        anyhow::bail!("unmatched closing item field placeholder");
    }
    expanded.push_str(remaining);
    Ok(expanded)
}

fn template_value(field: &str, value: Option<&FieldValue>) -> Result<String> {
    match value {
        None => anyhow::bail!("item has no field `{field}`"),
        Some(FieldValue::Empty) => Ok(String::new()),
        Some(FieldValue::Value(serde_json::Value::String(value))) => Ok(value.clone()),
        Some(FieldValue::Value(serde_json::Value::Number(value))) => Ok(value.to_string()),
        Some(FieldValue::Value(serde_json::Value::Bool(value))) => Ok(value.to_string()),
        Some(FieldValue::Value(serde_json::Value::Null)) => Ok(String::new()),
        Some(FieldValue::Value(
            value @ (serde_json::Value::Array(_) | serde_json::Value::Object(_)),
        )) => Ok(value.to_string()),
    }
}

fn shell_command(
    command: &str,
    item_id: &str,
    item_name: &str,
    cwd: Option<&Path>,
) -> std::process::Command {
    let mut process = std::process::Command::new("/bin/sh");
    process
        .arg("-c")
        .arg(command)
        .env("ITEM", item_id)
        .env("ITEM_NAME", item_name);
    if let Some(cwd) = cwd {
        process.current_dir(cwd);
    }
    process
}

/// What a handoff leaves for the shell to run.
pub(crate) fn handoff_script(item_id: &str, item_name: &str, command: &str) -> String {
    format!(
        "ITEM={}\nITEM_NAME={}\n{}\n",
        shell_quote(item_id),
        shell_quote(item_name),
        command,
    )
}

pub(crate) fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::keymap::ActionKind;

    #[test]
    fn action_field_placeholders_are_shell_quoted() {
        let mut item = Item::new("pkg-1");
        item.set_value("name", serde_json::Value::String("package's name".into()));
        item.set_value("version", serde_json::Value::from(7));

        let command = interpolate_command("npm install {{name}}@{{version}}", &item).unwrap();

        assert_eq!(command, "npm install 'package'\\''s name'@'7'");
    }

    #[test]
    fn action_field_placeholders_report_unknown_fields() {
        let item = Item::new("pkg-1");

        assert!(
            interpolate_command("upgrade {{unknown}}", &item)
                .unwrap_err()
                .to_string()
                .contains("no field")
        );
    }

    #[test]
    fn a_field_is_quoted_as_text_whatever_its_kind() {
        let mut item = Item::new("pkg 1");
        item.set_value("count", serde_json::Value::from(2));
        item.set_value("old", serde_json::Value::Bool(true));
        item.set_value("none", serde_json::Value::Null);
        item.set_value("tags", serde_json::json!(["a", "b"]));
        item.set_empty("blank");

        let command = interpolate_command(
            "x {{ id }} {{count}} {{old}} {{none}} {{tags}} {{blank}}",
            &item,
        )
        .unwrap();

        assert_eq!(command, r#"x 'pkg 1' '2' 'true' '' '["a","b"]' ''"#);
    }

    #[test]
    fn a_row_without_a_field_its_command_names_is_left_out_and_said_so() {
        let toml = r#"
    [list]
    command = "true"
    [actions]
    say = { run = "echo {{branch}}" }
    "#;
        let config = Config::with_views("", &[("v", toml)]).unwrap();
        let mut view = View::from_config(config.active_view());
        let ActionKind::Run(action) = view.config.actions["say"].kind.clone() else {
            panic!("it runs a command");
        };
        let mut named = Item::new("one");
        named.set_value("branch", serde_json::Value::String("main".into()));
        view.upsert_item(named);
        view.upsert_item(Item::new("two"));

        let made = row_commands(&view, &action, &[0, 1]);

        let commands: Vec<_> = made.rows.iter().map(|(row, _)| &row.command).collect();
        assert_eq!(commands, ["echo 'main'"]);
        assert!(made.left_out);
        let missing = "item has no field `branch`".to_string();
        assert_eq!(made.errors, [("two".to_string(), missing)]);
    }

    #[test]
    fn what_several_rows_make_stale_is_joined() {
        let rows = |ids: Option<&[&str]>| {
            Some(Invalidation {
                view: "repos".into(),
                items: ids.map(|ids| ids.iter().map(|id| id.to_string()).collect()),
            })
        };

        let joined = merge(rows(Some(&["a", "b"])), rows(Some(&["b", "c"])));
        assert_eq!(joined, rows(Some(&["a", "b", "c"])));
        assert_eq!(
            merge(rows(Some(&["a"])), rows(None)),
            rows(None),
            "all of it"
        );
        assert_eq!(merge(None, rows(Some(&["a"]))), rows(Some(&["a"])));
    }
}
