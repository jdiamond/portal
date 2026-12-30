//! CEL expressions in view elements, and in what an action hands to a view.
//!
//! A string field is either literal text or one expression wrapped in curlies,
//! as in `"{item.branch}"`. Text and expressions don't mix. Expressions are
//! compiled when the config loads and evaluated while rows are prepared, or when
//! an action runs, so a mistake in one is a config error, a marker in the row, or
//! a message.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, LazyLock};

use anyhow::Result;
use cel::common::ast::{EntryExpr, Expr, IdedEntryExpr, LiteralValue, operators};
use cel::objects::{Key, Map};
use cel::{Context, Env, ExecutionError, Program, Value as Cel};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use crate::item::{FieldValue, Item};
use crate::panics;

/// The functions Portal adds to CEL's own, since CEL has no `printf`.
const HELPERS: [&str; 3] = ["fixed", "truncate", "absolute"];

/// The most decimals `fixed` gives. Rust panics at some number of them, and
/// nobody reads this many.
const MAX_DIGITS: usize = 100;

/// What a row shows in place of text it couldn't work out.
pub const ERROR_MARKER: &str = "⚠";

/// The theme class of the error marker.
const ERROR_CLASS: &str = "error";

/// CEL's standard environment, built once: building it is slow.
static ENV: LazyLock<Arc<Env>> = LazyLock::new(|| Arc::new(Env::stdlib()));

/// Mistakes found in element expressions while rows are prepared, each told
/// once: the same expression can fail for every row, and again after a reload.
#[derive(Debug, Default)]
pub struct Reports {
    told: RefCell<HashSet<String>>,
    fresh: RefCell<Vec<String>>,
}

impl Reports {
    /// Note a mistake in the field written at `path`, unless it's been noted.
    pub fn report(&self, path: &str, message: &str) {
        if self.told.borrow_mut().insert(path.to_string()) {
            self.fresh.borrow_mut().push(format!("{path}: {message}"));
        }
    }

    /// The mistakes noted since the last call.
    pub fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.fresh.borrow_mut())
    }
}

/// A string field of an element.
#[derive(Debug, Clone)]
enum Text {
    Literal(String),
    Expression(Expression),
}

#[derive(Debug, Clone)]
struct Expression {
    program: Arc<Program>,
    /// The item fields it names, which read as `null` when the item lacks them.
    fields: Vec<String>,
    /// Every field it selects from a map, including from an `items` element,
    /// so each item in `items` has the same keys.
    all_fields: Vec<String>,
    /// Whether the expression reads `items`, so questions that don't need it
    /// skip building its maps.
    uses_items: bool,
}

/// The text and class an element works out for an item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rendered {
    pub text: String,
    /// A theme class, or `""` for none.
    pub class: String,
}

/// One piece of a cell: the `selector` that finds a raw value, the `format` that
/// turns it into text, and the `class` that styles it.
#[derive(Debug, Clone)]
pub struct Element {
    selector: Text,
    format: Option<Text>,
    class: Option<Text>,
    /// Where it was written, for error messages: `views.repos.table...`.
    path: String,
}

impl Element {
    /// Compile an element's fields. `path` says where they were written.
    pub fn compile(
        selector: &str,
        format: Option<&str>,
        class: Option<&str>,
        path: &str,
    ) -> Result<Self> {
        if selector.trim().is_empty() {
            anyhow::bail!("{path}.selector: cannot be empty");
        }
        let compile = |field: &str, source: &str, variables: &[&str]| {
            Text::compile(source, variables)
                .map_err(|error| anyhow::anyhow!("{path}.{field}: {error}"))
        };
        Ok(Self {
            selector: compile("selector", selector, &["item"])?,
            format: format
                .map(|text| compile("format", text, &["item", "value"]))
                .transpose()?,
            class: class
                .map(|text| compile("class", text, &["item", "value"]))
                .transpose()?,
            path: path.to_string(),
        })
    }

    /// The class, where it is written as text and not an expression.
    pub fn literal_class(&self) -> Option<&str> {
        match &self.class {
            Some(Text::Literal(class)) => Some(class),
            _ => None,
        }
    }

    /// Work out what the element shows for an item. Whatever goes wrong is
    /// passed to `report` with the path of the field, and shows as a marker
    /// where text was expected; this never fails.
    pub fn evaluate(&self, item: &Item, report: &mut impl FnMut(&str, &str)) -> Rendered {
        self.evaluate_in(&mut Row::new(item, &[self]), report)
    }

    /// As `evaluate`, for an element of a row that shares what its expressions
    /// need of the item.
    pub fn evaluate_in(&self, row: &mut Row, report: &mut impl FnMut(&str, &str)) -> Rendered {
        let mut report = |field: &str, message: &str| {
            report(&format!("{}.{field}", self.path), message);
        };
        let value = match &self.selector {
            Text::Literal(name) => field_value(row.item, name),
            Text::Expression(expression) => match expression.evaluate(row, None) {
                Ok(value) => value,
                Err(message) => return error_marker("selector", &message, &mut report),
            },
        };
        let mut text = match &self.format {
            None => natural(&value),
            Some(Text::Literal(text)) => text.clone(),
            Some(Text::Expression(expression)) => match expression.evaluate(row, Some(&value)) {
                Ok(result) => natural(&result),
                Err(message) => return error_marker("format", &message, &mut report),
            },
        };
        let class = match &self.class {
            None => String::new(),
            Some(Text::Literal(class)) => class.clone(),
            Some(Text::Expression(expression)) => match expression.evaluate(row, Some(&value)) {
                Ok(Cel::String(class)) => class.to_string(),
                Ok(Cel::Null) => String::new(),
                Ok(other) => {
                    report(
                        "class",
                        &format!("must give a class name or \"\", not {}", natural(&other)),
                    );
                    String::new()
                }
                Err(message) => {
                    report("class", &message);
                    String::new()
                }
            },
        };
        // A tab takes no room on screen, which would join what it separates.
        if text.contains('\t') {
            text = text.replace('\t', " ");
        }
        Rendered { text, class }
    }
}

fn error_marker(field: &str, message: &str, report: &mut impl FnMut(&str, &str)) -> Rendered {
    report(field, message);
    Rendered {
        text: ERROR_MARKER.into(),
        class: ERROR_CLASS.into(),
    }
}

impl Text {
    /// Literal text, or the expression inside one pair of curlies spanning it.
    fn compile(source: &str, variables: &[&str]) -> Result<Self> {
        let Some(inner) = source
            .strip_prefix('{')
            .and_then(|rest| rest.strip_suffix('}'))
        else {
            return Ok(Text::Literal(source.to_string()));
        };
        Expression::compile(inner, variables).map(Text::Expression)
    }
}

impl Expression {
    fn compile(source: &str, variables: &[&str]) -> Result<Self> {
        if source.trim().is_empty() {
            anyhow::bail!("the expression between the curlies is empty");
        }
        let program = panics::catch(|| Program::compile(source))
            .map_err(anyhow::Error::msg)?
            .map_err(|error| anyhow::anyhow!("{}", error.to_string().trim()))?;
        let references = program.references();
        for variable in references.variables() {
            if !variables.contains(&variable) {
                let mut names: Vec<String> =
                    variables.iter().map(|name| format!("`{name}`")).collect();
                let last = names.pop().unwrap_or_default();
                let names = match names.is_empty() {
                    true => last,
                    false => format!("{} and {last}", names.join(", ")),
                };
                anyhow::bail!("there is no variable `{variable}`; use {names}");
            }
        }
        for function in references.functions() {
            // Operators are named like `_+_`, `-_`, `!_` and `@in`.
            let operator = !function.starts_with(|c: char| c.is_alphabetic());
            if !operator && !HELPERS.contains(&function) && ENV.function(function).is_none() {
                anyhow::bail!("there is no function `{function}`");
            }
        }
        let uses_items = references.variables().contains(&"items");
        let fields = item_fields(&program.expression().expr);
        let all_fields = all_fields(&program.expression().expr);
        Ok(Self {
            program: Arc::new(program),
            fields,
            all_fields,
            uses_items,
        })
    }

    fn evaluate(&self, row: &mut Row, value: Option<&Cel>) -> Result<Cel, String> {
        let context = row.context();
        if let Some(value) = value {
            context.add_variable_from_value("value", value.clone());
        }
        execute(&self.program, context)
    }
}

/// What a program comes to. A panic, in a helper or in CEL, is an error like any
/// other: a mistake in one expression shouldn't end Portal.
fn execute(program: &Program, context: &Context) -> Result<Cel, String> {
    panics::catch(|| program.execute(context))?.map_err(|error| error.to_string())
}

/// An item prepared for evaluating all of a row's elements. What an expression
/// needs of the item is built the first time one asks, and shared by the rest.
pub struct Row<'a> {
    item: &'a Item,
    /// Fields that expressions of the row name, which read `null` if missing.
    named: Vec<&'a str>,
    context: Option<Context<'static, 'static>>,
}

impl<'a> Row<'a> {
    /// A row of `item` that will be shown with `elements`.
    pub fn new(item: &'a Item, elements: &[&'a Element]) -> Self {
        let mut named = Vec::new();
        for element in elements {
            let texts = [
                Some(&element.selector),
                element.format.as_ref(),
                element.class.as_ref(),
            ];
            for text in texts.into_iter().flatten() {
                if let Text::Expression(expression) = text {
                    named.extend(expression.fields.iter().map(String::as_str));
                }
            }
        }
        Self {
            item,
            named,
            context: None,
        }
    }

    /// The CEL context with `item` bound, made on first use.
    fn context(&mut self) -> &mut Context<'static, 'static> {
        self.context.get_or_insert_with(|| {
            let mut context = Context::with_env(ENV.clone());
            add_helpers(&mut context);
            context.add_variable_from_value("item", item_map(self.item, &self.named));
            context
        })
    }
}

/// An item's fields as a CEL map, with `id`, and with each of `named` that the
/// item lacks as `null`.
fn item_map(item: &Item, named: &[&str]) -> Cel {
    let mut fields: HashMap<Key, Cel> = HashMap::new();
    for name in named {
        fields.insert(Key::from(*name), Cel::Null);
    }
    fields.insert(Key::from("id"), Cel::String(Arc::new(item.id.clone())));
    for (name, value) in item.fields() {
        fields.insert(Key::from(name), field_to_cel(value));
    }
    Cel::Map(Map {
        map: Arc::new(fields),
    })
}

/// What the expression of an `Argument` sees.
#[derive(Debug, Clone, Copy)]
pub struct Scope<'a> {
    /// The current item, if there is one.
    pub item: Option<&'a Item>,
    /// The name of the view.
    pub view: &'a str,
    /// The vars the view declares, with their defaults.
    pub vars: &'a toml::Table,
    /// What those vars have been set to since, which stands in for the defaults.
    pub args: &'a [(String, String)],
}

/// A value an action works out when it runs: literal text, or one expression
/// that sees `item`, the current item, `vars`, the vars of the view it runs in,
/// with what that was opened with, and `view`, which has that view's `name`. It
/// compiles as the config is read, so a mistake in it shows then.
#[derive(Debug, Clone)]
pub struct Argument {
    source: String,
    text: Text,
}

impl Argument {
    pub fn compile(source: &str) -> Result<Self> {
        Self::seeing(source, &["item", "vars", "view"])
    }

    /// Compile a question to ask before an action runs. As well as what any
    /// action's value sees, it sees `count`, how many items the action will run
    /// on, and `items`, those items as a list of maps with the same fields as
    /// `item`.
    pub fn question(source: &str) -> Result<Self> {
        Self::seeing(source, &["item", "vars", "view", "count", "items"])
    }

    /// Compile a view's title, which is about the view and not an item, so it
    /// sees only `vars`.
    pub fn title(source: &str) -> Result<Self> {
        Self::seeing(source, &["vars"])
    }

    fn seeing(source: &str, variables: &[&str]) -> Result<Self> {
        Ok(Self {
            source: source.to_string(),
            text: Text::compile(source, variables)?,
        })
    }

    /// What was written.
    pub fn source(&self) -> &str {
        &self.source
    }

    /// The text, where it is written as text and not an expression.
    pub fn literal(&self) -> Option<&str> {
        match &self.text {
            Text::Literal(text) => Some(text),
            Text::Expression(_) => None,
        }
    }

    /// Whether it reads the current item, so that it can't be worked out with
    /// none.
    pub fn needs_item(&self) -> bool {
        match &self.text {
            Text::Literal(_) => false,
            Text::Expression(expression) => expression
                .program
                .references()
                .variables()
                .contains(&"item"),
        }
    }

    /// The text it comes to. A result that is `null` or a list or map is an
    /// error, since there is no text for it.
    pub fn evaluate(&self, scope: &Scope) -> Result<String, String> {
        self.evaluate_optional(scope)?
            .ok_or_else(|| "gave no value (`null`)".to_string())
    }

    /// As `evaluate`, but `null` is no value and not an error.
    pub fn evaluate_optional(&self, scope: &Scope) -> Result<Option<String>, String> {
        self.evaluate_counting(scope, None, &[])
    }

    /// The text of a question, with the items the action will run on. `count`
    /// is their number, and `items` their maps; both come from `items`.
    pub fn ask(&self, scope: &Scope, items: &[Item]) -> Result<String, String> {
        self.evaluate_counting(scope, Some(items.len()), items)?
            .ok_or_else(|| "gave no text (`null`)".to_string())
    }

    /// Whether it comes to `true`. Anything but `true` or `false` is an error.
    pub fn holds(&self, scope: &Scope) -> Result<bool, String> {
        match self.value(scope, None, &[])? {
            Cel::Bool(holds) => Ok(holds),
            _ => Err("must give true or false".into()),
        }
    }

    /// The IDs it comes to: none for `null`, those of a list, or the one a text
    /// or number is. Whatever else a list holds is an error.
    pub fn evaluate_ids(&self, scope: &Scope) -> Result<Vec<String>, String> {
        match self.value(scope, None, &[])? {
            Cel::Null => Ok(Vec::new()),
            Cel::List(list) => list
                .iter()
                .map(|id| match id {
                    Cel::List(_) | Cel::Map(_) | Cel::Null => {
                        Err("must give IDs, text or numbers".to_string())
                    }
                    id => Ok(natural(id)),
                })
                .collect(),
            Cel::Map(_) => Err("must give an ID or a list of them, not a map".into()),
            other => Ok(vec![natural(&other)]),
        }
    }

    fn evaluate_counting(
        &self,
        scope: &Scope,
        count: Option<usize>,
        items: &[Item],
    ) -> Result<Option<String>, String> {
        match self.value(scope, count, items)? {
            Cel::Null => Ok(None),
            Cel::List(_) | Cel::Map(_) => {
                Err("must give text or a number, not a list or a map".into())
            }
            other => Ok(Some(natural(&other))),
        }
    }

    /// What it comes to, as CEL has it.
    fn value(&self, scope: &Scope, count: Option<usize>, items: &[Item]) -> Result<Cel, String> {
        let expression = match &self.text {
            Text::Literal(text) => return Ok(Cel::String(Arc::new(text.clone()))),
            Text::Expression(expression) => expression,
        };
        let mut context = Context::with_env(ENV.clone());
        add_helpers(&mut context);
        let named: Vec<&str> = expression.fields.iter().map(String::as_str).collect();
        context.add_variable_from_value(
            "item",
            scope.item.map_or(Cel::Null, |item| item_map(item, &named)),
        );
        context.add_variable_from_value("vars", vars_map(scope.vars, scope.args));
        let name = Cel::String(Arc::new(scope.view.to_string()));
        let view = HashMap::from([(Key::from("name"), name)]);
        context.add_variable_from_value(
            "view",
            Cel::Map(Map {
                map: Arc::new(view),
            }),
        );
        if let Some(count) = count {
            context.add_variable_from_value(
                "count",
                Cel::Int(i64::try_from(count).unwrap_or(i64::MAX)),
            );
            if expression.uses_items {
                let mut item_names: Vec<&str> =
                    expression.all_fields.iter().map(String::as_str).collect();
                for item in items {
                    for (name, _) in item.fields() {
                        if !item_names.contains(&name) {
                            item_names.push(name);
                        }
                    }
                }
                let list: Vec<Cel> = items
                    .iter()
                    .map(|item| item_map(item, &item_names))
                    .collect();
                context.add_variable_from_value("items", Cel::List(Arc::new(list)));
            }
        }
        execute(&expression.program, &context)
    }
}

impl<'de> Deserialize<'de> for Argument {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::compile(&String::deserialize(deserializer)?).map_err(D::Error::custom)
    }
}

// What was written says all there is to compare.
impl PartialEq for Argument {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source
    }
}

impl Eq for Argument {}

impl Hash for Argument {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.source.hash(state);
    }
}

/// The value of a var that has been set to this text, which is of the type of the
/// var's default. A list gets the text as its only entry, or none if it's empty.
/// An error says what the text should have been.
pub(crate) fn var_value(default: &toml::Value, text: &str) -> Result<Cel, String> {
    let needs = |what: &str| format!("`{text}` isn't {what}, as the var's default is");
    Ok(match default {
        toml::Value::Boolean(_) => {
            Cel::Bool(text.parse().map_err(|_error| needs("`true` or `false`"))?)
        }
        toml::Value::Integer(_) => {
            Cel::Int(text.parse().map_err(|_error| needs("a whole number"))?)
        }
        toml::Value::Float(_) => Cel::Float(text.parse().map_err(|_error| needs("a number"))?),
        toml::Value::Array(_) if text.is_empty() => Cel::List(Arc::default()),
        toml::Value::Array(_) => Cel::List(Arc::new(vec![Cel::String(Arc::new(text.to_string()))])),
        _ => Cel::String(Arc::new(text.to_string())),
    })
}

/// The text to set each of these vars to, among `declared`, those of the view
/// whose vars they are, worked out as `evaluate` does from `scope`, that of the
/// view on screen. All of them or none: an error names the var that failed.
pub(crate) fn var_values(
    values: &BTreeMap<String, Argument>,
    declared: &toml::Table,
    scope: &Scope,
) -> Result<Vec<(String, String)>, String> {
    let value = |(var, argument): (&String, &Argument)| {
        let value = argument.evaluate(scope).and_then(|value| {
            if value.contains('\0') {
                return Err("holds a NUL, which can't be passed on".to_string());
            }
            var_value(&declared[var], &value)?;
            Ok(value)
        });
        match value {
            Ok(value) => Ok((var.clone(), value)),
            Err(message) => Err(format!("{var}: {message}")),
        }
    };
    values.iter().map(value).collect()
}

/// A view's vars as a CEL map. What has been set since replaces the default, and
/// was checked to fit its type then.
fn vars_map(vars: &toml::Table, args: &[(String, String)]) -> Cel {
    let mut map: HashMap<Key, Cel> = vars
        .iter()
        .map(|(name, value)| (Key::from(name.as_str()), toml_to_cel(value)))
        .collect();
    for (name, text) in args {
        let value = vars
            .get(name)
            .and_then(|default| var_value(default, text).ok())
            .unwrap_or_else(|| Cel::String(Arc::new(text.clone())));
        map.insert(Key::from(name.as_str()), value);
    }
    Cel::Map(Map { map: Arc::new(map) })
}

fn toml_to_cel(value: &toml::Value) -> Cel {
    match value {
        toml::Value::String(text) => Cel::String(Arc::new(text.clone())),
        toml::Value::Integer(number) => Cel::Int(*number),
        toml::Value::Float(number) => Cel::Float(*number),
        toml::Value::Boolean(value) => Cel::Bool(*value),
        toml::Value::Datetime(date) => Cel::String(Arc::new(date.to_string())),
        toml::Value::Array(items) => Cel::List(Arc::new(items.iter().map(toml_to_cel).collect())),
        toml::Value::Table(table) => Cel::Map(Map {
            map: Arc::new(
                table
                    .iter()
                    .map(|(name, value)| (Key::from(name.as_str()), toml_to_cel(value)))
                    .collect(),
            ),
        }),
    }
}

/// The value a field name finds in an item: `null` when it has none.
fn field_value(item: &Item, name: &str) -> Cel {
    match item.field(name) {
        Some(value) => field_to_cel(value),
        None if name == "id" => Cel::String(Arc::new(item.id.clone())),
        None => Cel::Null,
    }
}

fn field_to_cel(field: &FieldValue) -> Cel {
    match field {
        FieldValue::Empty => Cel::Null,
        FieldValue::Value(value) => json_to_cel(value),
    }
}

/// JSON as CEL values, with every whole number an `int` so that arithmetic and
/// comparisons between numbers work.
fn json_to_cel(value: &Value) -> Cel {
    match value {
        Value::Null => Cel::Null,
        Value::Bool(value) => Cel::Bool(*value),
        Value::Number(number) => match (number.as_i64(), number.as_u64()) {
            (Some(int), _) => Cel::Int(int),
            (None, Some(uint)) => Cel::UInt(uint),
            (None, None) => Cel::Float(number.as_f64().unwrap_or(f64::NAN)),
        },
        Value::String(text) => Cel::String(Arc::new(text.clone())),
        Value::Array(items) => Cel::List(Arc::new(items.iter().map(json_to_cel).collect())),
        Value::Object(fields) => Cel::Map(Map {
            map: Arc::new(
                fields
                    .iter()
                    .map(|(name, value)| (Key::from(name.as_str()), json_to_cel(value)))
                    .collect(),
            ),
        }),
    }
}

/// How a value reads as text: `null` is nothing, and everything else is itself.
fn natural(value: &Cel) -> String {
    match value {
        Cel::Null => String::new(),
        Cel::String(text) => text.to_string(),
        Cel::Int(number) => number.to_string(),
        Cel::UInt(number) => number.to_string(),
        Cel::Float(number) => number.to_string(),
        Cel::Bool(value) => value.to_string(),
        Cel::Bytes(bytes) => String::from_utf8_lossy(bytes).into_owned(),
        other => other
            .json()
            .map_or_else(|_| format!("{other:?}"), |json| json.to_string()),
    }
}

fn add_helpers(context: &mut Context) {
    context
        .add_function(
            "fixed",
            |number: Cel, digits: i64| -> Result<Cel, ExecutionError> {
                let number = match number {
                    Cel::Int(number) => number as f64,
                    Cel::UInt(number) => number as f64,
                    Cel::Float(number) => number,
                    other => {
                        return Err(ExecutionError::function_error(
                            "fixed",
                            format!("needs a number, not {}", natural(&other)),
                        ));
                    }
                };
                let digits = usize::try_from(digits)
                    .ok()
                    .filter(|digits| *digits <= MAX_DIGITS)
                    .ok_or_else(|| {
                        ExecutionError::function_error(
                            "fixed",
                            format!("digits must be from 0 to {MAX_DIGITS}, not {digits}"),
                        )
                    })?;
                Ok(Cel::String(Arc::new(format!("{number:.digits$}"))))
            },
        )
        .expect("`fixed` is not a CEL function");
    context
        .add_function("truncate", |text: Arc<String>, max: i64| -> String {
            let max = usize::try_from(max).unwrap_or(0);
            if text.chars().count() <= max {
                return text.to_string();
            }
            let kept: String = text.chars().take(max.saturating_sub(1)).collect();
            if max == 0 { kept } else { format!("{kept}…") }
        })
        .expect("`truncate` is not a CEL function");
    context
        .add_function(
            "absolute",
            |path: Arc<String>| -> Result<Cel, ExecutionError> {
                absolute_path(&path)
                    .map(|path| Cel::String(Arc::new(path)))
                    .map_err(|error| ExecutionError::function_error("absolute", error))
            },
        )
        .expect("`absolute` is not a CEL function");
}

/// A path from the root, with `.` and `..` worked out as text, without looking
/// at the disk. One that isn't from the root starts where Portal did.
fn absolute_path(path: &str) -> Result<String, String> {
    let mut parts: Vec<String> = Vec::new();
    let start = if path.starts_with('/') {
        String::new()
    } else {
        std::env::current_dir()
            .map_err(|error| format!("can't tell where Portal is: {error}"))?
            .to_string_lossy()
            .into_owned()
    };
    for part in start.split('/').chain(path.split('/')) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part.to_string()),
        }
    }
    Ok(format!("/{}", parts.join("/")))
}

/// Whether a field is read off `item`.
fn is_item(expression: &Expr) -> bool {
    matches!(expression, Expr::Ident(name) if name == "item")
}

/// The fields an expression reads off `item`, as `item.name` or `item["name"]`.
fn item_fields(expression: &Expr) -> Vec<String> {
    fields_selected(expression, true)
}

/// Every field an expression selects from a map, so each map in `items` has
/// the same keys.
fn all_fields(expression: &Expr) -> Vec<String> {
    fields_selected(expression, false)
}

fn fields_selected(expression: &Expr, only_item: bool) -> Vec<String> {
    let mut fields = Vec::new();
    let mut waiting = vec![expression];
    while let Some(expression) = waiting.pop() {
        match expression {
            Expr::Select(select) => {
                if !only_item || is_item(&select.operand.expr) {
                    fields.push(select.field.clone());
                }
                waiting.push(&select.operand.expr);
            }
            Expr::Call(call) => {
                if let [of, index] = &call.args[..]
                    && call.func_name == operators::INDEX
                    && (!only_item || is_item(&of.expr))
                    && let Expr::Literal(LiteralValue::String(name)) = &index.expr
                {
                    fields.push(name.inner().to_string());
                }
                waiting.extend(call.target.iter().map(|target| &target.expr));
                waiting.extend(call.args.iter().map(|arg| &arg.expr));
            }
            Expr::List(list) => waiting.extend(list.elements.iter().map(|item| &item.expr)),
            Expr::Map(map) => waiting.extend(map.entries.iter().flat_map(entry)),
            Expr::Struct(made) => waiting.extend(made.entries.iter().flat_map(entry)),
            // What `all`, `exists`, `map` and `filter` are written out as.
            Expr::Comprehension(over) => waiting.extend([
                &over.iter_range.expr,
                &over.accu_init.expr,
                &over.loop_cond.expr,
                &over.loop_step.expr,
                &over.result.expr,
            ]),
            Expr::Ident(_) | Expr::Literal(_) | Expr::Unspecified => {}
        }
    }
    fields
}

/// What an entry of a map or a struct is worked out from.
fn entry(entry: &IdedEntryExpr) -> Vec<&Expr> {
    match &entry.expr {
        EntryExpr::MapEntry(entry) => vec![&entry.key.expr, &entry.value.expr],
        EntryExpr::StructField(field) => vec![&field.value.expr],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(fields: &[(&str, Value)]) -> Item {
        let mut item = Item::new("item-1");
        for (name, value) in fields {
            item.set_value(*name, value.clone());
        }
        item
    }

    fn element(selector: &str, format: Option<&str>, class: Option<&str>) -> Element {
        Element::compile(selector, format, class, "test").unwrap()
    }

    fn render(element: &Element, item: &Item) -> (Rendered, Vec<(String, String)>) {
        let mut reports = Vec::new();
        let rendered = element.evaluate(item, &mut |path, message| {
            reports.push((path.to_string(), message.to_string()));
        });
        (rendered, reports)
    }

    fn text(element: &Element, item: &Item) -> String {
        let (rendered, reports) = render(element, item);
        assert!(reports.is_empty(), "unexpected errors: {reports:?}");
        rendered.text
    }

    #[test]
    fn the_elements_of_a_row_share_the_item_and_each_gets_its_own_value() {
        let item = item(&[("a", Value::from(1)), ("b", Value::from(2))]);
        let first = element("a", Some("{value + 10}"), None);
        let second = element(
            "b",
            Some("{string(value) + (item.missing == null ? \"!\" : \"?\")}"),
            None,
        );
        let third = element("{item.a + item.b}", None, None);
        let mut row = Row::new(&item, &[&first, &second, &third]);
        let mut texts = Vec::new();
        for element in [&first, &second, &third, &first] {
            texts.push(element.evaluate_in(&mut row, &mut |_, _| {}).text);
        }
        assert_eq!(texts, ["11", "2!", "3", "11"]);
    }

    #[test]
    fn a_literal_selector_names_a_field() {
        let item = item(&[("branch", Value::from("main"))]);
        assert_eq!(text(&element("branch", None, None), &item), "main");
    }

    #[test]
    fn an_expression_selector_computes_the_value() {
        let item = item(&[("branch", Value::from("main"))]);
        let element = element(r#"{item.branch + "!"}"#, None, None);
        assert_eq!(text(&element, &item), "main!");
    }

    #[test]
    fn missing_and_null_fields_are_null_and_render_nothing() {
        let item = item(&[("nothing", Value::Null)]);
        assert_eq!(text(&element("missing", None, None), &item), "");
        assert_eq!(text(&element("nothing", None, None), &item), "");
        assert_eq!(text(&element("{item.missing}", None, None), &item), "");
        let fallback = element("missing", Some(r#"{value != null ? value : "…"}"#), None);
        assert_eq!(text(&fallback, &item), "…");
    }

    #[test]
    fn zero_false_and_empty_collections_render_naturally() {
        let item = item(&[
            ("zero", Value::from(0)),
            ("no", Value::Bool(false)),
            ("list", Value::Array(vec![])),
        ]);
        assert_eq!(text(&element("zero", None, None), &item), "0");
        assert_eq!(text(&element("no", None, None), &item), "false");
        assert_eq!(text(&element("list", None, None), &item), "[]");
        assert_eq!(text(&element("{item.zero}", None, None), &item), "0");
    }

    #[test]
    fn an_empty_string_renders_nothing() {
        let item = item(&[("empty", Value::from(""))]);
        assert_eq!(text(&element("empty", None, None), &item), "");
    }

    #[test]
    fn a_literal_format_is_the_text() {
        let item = item(&[("even", Value::Bool(true))]);
        assert_eq!(text(&element("even", Some("—"), None), &item), "—");
    }

    #[test]
    fn a_format_expression_sees_item_and_value() {
        let item = item(&[("ahead", Value::from(3)), ("name", Value::from("repo"))]);
        let element = element(
            "ahead",
            Some(r#"{value > 0 ? "↑" + string(value) + " " + item.name : ""}"#),
            None,
        );
        assert_eq!(text(&element, &item), "↑3 repo");
        let none = item_with_ahead(0);
        assert_eq!(text(&element, &none), "");
    }

    fn item_with_ahead(count: i64) -> Item {
        item(&[("ahead", Value::from(count)), ("name", Value::from("repo"))])
    }

    #[test]
    fn booleans_map_to_glyphs_with_explicit_conditions() {
        let element = element("staged", Some(r#"{value == true ? "S" : ""}"#), None);
        assert_eq!(text(&element, &item(&[("staged", Value::Bool(true))])), "S");
        assert_eq!(text(&element, &item(&[("staged", Value::Bool(false))])), "");
        // A field details haven't reported yet is null, which isn't `true`.
        assert_eq!(text(&element, &Item::new("x")), "");
    }

    #[test]
    fn a_class_is_literal_or_an_expression() {
        let item = item(&[("major", Value::Bool(true))]);
        let literal = element("major", Some("x"), Some("warning"));
        assert_eq!(render(&literal, &item).0.class, "warning");

        let expression = element(
            "major",
            None,
            Some(r#"{value == true ? "error" : "success"}"#),
        );
        assert_eq!(render(&expression, &item).0.class, "error");
        let minor = self::item(&[("major", Value::Bool(false))]);
        assert_eq!(render(&expression, &minor).0.class, "success");
        let blank = element("major", Some("x"), Some(r#"{value ? "error" : ""}"#));
        assert_eq!(render(&blank, &item).0.class, "error");
    }

    #[test]
    fn a_failing_expression_shows_a_marker_and_reports_where() {
        let item = item(&[("n", Value::from(1))]);
        let (rendered, reports) = render(&element("{item.n + \"a\"}", None, None), &item);
        assert_eq!(rendered.text, ERROR_MARKER);
        assert_eq!(rendered.class, "error");
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].0, "test.selector");

        // A null where a boolean is needed is an error, not a quiet false.
        let (rendered, reports) = render(&element("n", Some("{item.gone ? 1 : 2}"), None), &item);
        assert_eq!(rendered.text, ERROR_MARKER);
        assert_eq!(reports[0].0, "test.format");
    }

    #[test]
    fn a_bad_class_reports_and_leaves_the_text() {
        let item = item(&[("n", Value::from(1))]);
        let (rendered, reports) = render(&element("n", None, Some("{value}")), &item);
        assert_eq!(rendered.text, "1");
        assert_eq!(rendered.class, "");
        assert_eq!(reports[0].0, "test.class");
    }

    #[test]
    fn whole_numbers_support_arithmetic() {
        let item = item(&[("n", Value::from(3))]);
        assert_eq!(text(&element("{item.n + 1}", None, None), &item), "4");
        assert_eq!(
            text(
                &element("{item.n * 2 > 5 ? \"big\" : \"small\"}", None, None),
                &item
            ),
            "big"
        );
    }

    /// What an expression gives for an item, or `None` if it failed.
    fn try_text(source: &str, item: &Item) -> Option<String> {
        let (rendered, reports) = render(&element(source, None, None), item);
        reports.is_empty().then_some(rendered.text)
    }

    #[test]
    fn ints_and_doubles_compare_but_do_not_mix_in_arithmetic() {
        let item = item(&[
            ("i", Value::from(3)),
            ("f", Value::from(1.5)),
            ("whole", Value::from(3.0)),
        ]);
        // As in CEL itself, arithmetic needs both sides the same type.
        for mixed in [
            "{item.f + 1}",
            "{item.i + item.f}",
            "{item.i / 2.0}",
            "{item.whole + 1}",
        ] {
            assert_eq!(try_text(mixed, &item), None, "{mixed}");
        }
        // Comparisons mix, and `double` and `int` convert.
        for (source, expected) in [
            ("{item.f + 1.0}", "2.5"),
            ("{double(item.i) + item.f}", "4.5"),
            ("{double(item.i) / 2.0}", "1.5"),
            ("{item.i / 2}", "1"),
            ("{int(item.f * 2.0)}", "3"),
            ("{item.f > 1}", "true"),
            ("{item.i > 1.5}", "true"),
            ("{item.i == 3.0}", "true"),
            ("{-item.f}", "-1.5"),
            ("{item.i % 2}", "1"),
        ] {
            assert_eq!(
                try_text(source, &item).as_deref(),
                Some(expected),
                "{source}"
            );
        }
    }

    #[test]
    fn a_null_is_equal_to_nothing_and_ordered_against_nothing() {
        let item = item(&[("n", Value::Null)]);
        assert_eq!(try_text("{item.n == 0}", &item).as_deref(), Some("false"));
        assert_eq!(
            try_text("{item.n != null}", &item).as_deref(),
            Some("false")
        );
        // Everything that needs a number or a boolean fails on null.
        for source in [
            "{item.n > 0}",
            "{item.n && true}",
            "{!item.n}",
            "{false || item.n}",
            "{item.n ? 1 : 2}",
        ] {
            assert_eq!(try_text(source, &item), None, "{source}");
        }
    }

    #[test]
    fn id_reads_the_item_id_unless_a_field_says_otherwise() {
        let item = Item::new("abc");
        assert_eq!(text(&element("id", None, None), &item), "abc");
        assert_eq!(text(&element("{item.id}", None, None), &item), "abc");
    }

    #[test]
    fn helpers_format_numbers_and_shorten_text() {
        let item = item(&[
            ("size", Value::from(1.5)),
            ("name", Value::from("abcdefgh")),
        ]);
        assert_eq!(
            text(&element("{fixed(item.size, 2)}", None, None), &item),
            "1.50"
        );
        assert_eq!(text(&element("{fixed(3, 1)}", None, None), &item), "3.0");
        assert_eq!(
            text(&element("{truncate(item.name, 5)}", None, None), &item),
            "abcd…"
        );
        assert_eq!(
            text(&element("{truncate(item.name, 20)}", None, None), &item),
            "abcdefgh"
        );
    }

    #[test]
    fn fixed_says_how_many_digits_it_can_give() {
        let item = item(&[]);
        assert_eq!(
            text(&element("{fixed(1, 100)}", None, None), &item).len(),
            102
        );
        for digits in ["-1", "101", "70000"] {
            let source = format!("{{fixed(1.5, {digits})}}");
            let (rendered, reports) = render(&element(&source, None, None), &item);
            assert_eq!(rendered.text, ERROR_MARKER);
            assert!(
                reports[0].1.contains("digits must be from 0 to 100"),
                "{reports:?}"
            );
        }
    }

    #[test]
    fn a_function_that_panics_is_an_error() {
        let mut context = Context::with_env(ENV.clone());
        context
            .add_function("broken", |_: i64| -> i64 { panic!("oh no") })
            .unwrap();
        let program = Program::compile("broken(1)").unwrap();
        let error = execute(&program, &context).unwrap_err();
        assert_eq!(error, "panicked, which is a bug: oh no");

        // What it was given still works.
        let program = Program::compile("1 + 1").unwrap();
        assert_eq!(execute(&program, &context), Ok(Cel::Int(2)));
    }

    #[test]
    fn standard_functions_work() {
        let item = item(&[("name", Value::from("portal"))]);
        let element = element(
            "{item.name.startsWith(\"po\") ? item.name.size() : 0}",
            None,
            None,
        );
        assert_eq!(text(&element, &item), "6");
    }

    #[test]
    fn compile_errors_name_the_field() {
        let error = |selector: &str, format: Option<&str>| {
            Element::compile(selector, format, None, "views.v.table.columns[0]")
                .unwrap_err()
                .to_string()
        };
        assert!(error("{item.a +}", None).starts_with("views.v.table.columns[0].selector: "));
        assert!(error("{}", None).contains("columns[0].selector: the expression"));
        assert!(error("{other.a}", None).contains("no variable `other`"));
        assert!(error("{value}", None).contains("no variable `value`"));
        assert!(error("a", Some("{value + item.nope.bogus(1)}")).contains("no function `bogus`"));
        assert!(error("", None).contains("selector: cannot be empty"));
    }

    #[test]
    fn text_and_expressions_do_not_mix() {
        // Not wrapped as a whole, so it is literal text.
        let literal = Element::compile("a", Some("↑{value}"), None, "p").unwrap();
        let item = item(&[("a", Value::from(1))]);
        assert_eq!(text(&literal, &item), "↑{value}");
        assert!(Element::compile("a", Some("{value} and {value}"), None, "p").is_err());
    }

    #[test]
    fn it_finds_the_fields_an_expression_reads() {
        for (source, expected) in [
            (
                r#"item.a + item . b + item["c"] + "item.d" + other.item.e + item.f.g"#,
                vec!["a", "b", "c", "f"],
            ),
            (
                "item.tags.exists(tag, tag == item.owner)",
                vec!["owner", "tags"],
            ),
            (
                "[item.a, {'k': item.b}, size(item.c)] != []",
                vec!["a", "b", "c"],
            ),
            ("item.a ? 'x' : -item['b']", vec!["a", "b"]),
        ] {
            let program = Program::compile(source).unwrap();
            let mut fields = item_fields(&program.expression().expr);
            fields.sort();
            fields.dedup();
            assert_eq!(fields, expected, "{source}");
        }
    }

    fn argument(source: &str) -> Argument {
        Argument::compile(source).unwrap()
    }

    /// What an expression sees in view `v`, with its vars at their defaults.
    fn scope<'a>(item: Option<&'a Item>, vars: &'a toml::Table) -> Scope<'a> {
        Scope {
            item,
            view: "v",
            vars,
            args: &[],
        }
    }

    fn vars(toml: &str) -> toml::Table {
        toml::from_str(toml).unwrap()
    }

    #[test]
    fn an_argument_is_text_or_an_expression_over_the_item_and_the_vars() {
        let item = item(&[
            ("path", Value::from("/code/one")),
            ("count", Value::from(3)),
        ]);
        let vars = vars("root = \".\"\nroots = [\"a\", \"b\"]\nlimit = 5\n");
        let evaluate = |source: &str| argument(source).evaluate(&scope(Some(&item), &vars));

        assert_eq!(evaluate("path"), Ok("path".into()), "text is text");
        assert_eq!(evaluate("{item.path}"), Ok("/code/one".into()));
        assert_eq!(evaluate("{item.id}"), Ok("item-1".into()));
        assert_eq!(evaluate("{vars.root + \"/..\"}"), Ok("./..".into()));
        assert_eq!(evaluate("{vars.roots[1]}"), Ok("b".into()));
        assert_eq!(evaluate("{item.count + vars.limit}"), Ok("8".into()));
        assert_eq!(evaluate("{truncate(item.path, 5)}"), Ok("/cod…".into()));
    }

    #[test]
    fn what_a_view_was_opened_with_replaces_the_default_in_vars() {
        let vars = vars("root = \".\"\n");
        let args = [("root".to_string(), "/a/b".to_string())];
        assert_eq!(
            argument("{vars.root + \"/..\"}").evaluate(&Scope {
                args: &args,
                ..scope(None, &vars)
            }),
            Ok("/a/b/..".into())
        );
    }

    #[test]
    fn a_var_that_is_set_keeps_the_type_of_its_default() {
        let vars = vars("on = false\nlimit = 5\nratio = 0.5\nroots = [\"a\", \"b\"]\nid = \"1\"\n");
        let evaluate = |source: &str, var: &str, text: &str| {
            let args = [(var.to_string(), text.to_string())];
            argument(source).evaluate(&Scope {
                args: &args,
                ..scope(None, &vars)
            })
        };
        assert_eq!(evaluate("{!vars.on}", "on", "true"), Ok("false".into()));
        assert_eq!(evaluate("{!vars.on}", "on", "false"), Ok("true".into()));
        assert_eq!(evaluate("{vars.limit + 1}", "limit", "7"), Ok("8".into()));
        assert_eq!(evaluate("{vars.ratio * 2.0}", "ratio", "2"), Ok("4".into()));
        assert_eq!(evaluate("{vars.roots[0]}", "roots", "c"), Ok("c".into()));
        assert_eq!(evaluate("{size(vars.roots)}", "roots", ""), Ok("0".into()));
        assert_eq!(evaluate("{vars.id + \"0\"}", "id", "2"), Ok("20".into()));
    }

    #[test]
    fn text_that_doesnt_fit_a_vars_type_says_what_would() {
        for (default, text, what) in [
            ("v = false", "yes", "`yes` isn't `true` or `false`"),
            ("v = 5", "1.5", "`1.5` isn't a whole number"),
            ("v = 0.5", "half", "`half` isn't a number"),
        ] {
            let error = var_value(&vars(default)["v"], text).unwrap_err();
            assert!(error.contains(what), "{error}");
        }
    }

    #[test]
    fn an_argument_reads_the_name_of_the_view_and_nothing_else_of_it() {
        let vars = vars("");
        let evaluate = |source: &str| argument(source).evaluate(&scope(None, &vars));

        assert_eq!(evaluate("{view.name}"), Ok("v".into()));
        assert!(evaluate("{view.label}").is_err());
        assert!(!argument("{view.name}").needs_item());
        let question = Argument::question("{view.name}").unwrap();
        assert_eq!(question.ask(&scope(None, &vars), &[]), Ok("v".into()));
        // A title is about the view it is written in.
        let error = Argument::title("{view.name}").unwrap_err();
        assert!(error.to_string().contains("no variable `view`"), "{error}");
    }

    #[test]
    fn an_argument_says_when_it_needs_the_item() {
        assert!(argument("{item.path}").needs_item());
        assert!(argument("{vars.root + item.id}").needs_item());
        assert!(!argument("{vars.root}").needs_item());
        assert!(!argument("item.path").needs_item(), "that is text");
    }

    #[test]
    fn an_argument_must_come_to_text_or_a_number() {
        let item = item(&[
            ("path", Value::from("/x")),
            ("tags", Value::from(vec!["a"])),
        ]);
        let vars = vars("");
        let evaluate = |source: &str| argument(source).evaluate(&scope(Some(&item), &vars));

        let missing = evaluate("{item.nothing}").unwrap_err();
        assert!(missing.contains("no value"), "{missing}");
        let list = evaluate("{item.tags}").unwrap_err();
        assert!(list.contains("text or a number"), "{list}");
        assert!(evaluate("{item.path + 1}").is_err(), "CEL is strict");
        assert_eq!(evaluate("{1 + 1}"), Ok("2".into()));
        assert_eq!(evaluate("{true}"), Ok("true".into()));
    }

    #[test]
    fn an_argument_knows_item_and_vars_and_nothing_else() {
        let error = Argument::compile("{value}").unwrap_err();
        let error = error.to_string();
        assert!(error.contains("no variable `value`"), "{error}");
        assert!(error.contains("use `item`, `vars` and `view`"), "{error}");
        // `vars` is no variable of an element.
        let error = Element::compile("{vars.x}", None, None, "test").unwrap_err();
        assert!(error.to_string().contains("use `item`"), "{error}");
    }

    #[test]
    fn absolute_works_out_dots_without_looking_at_the_disk() {
        let vars = vars("");
        let evaluate = |source: &str| argument(source).evaluate(&scope(None, &vars));

        assert_eq!(evaluate("{absolute(\"/a/b/../c/.\")}"), Ok("/a/c".into()));
        assert_eq!(evaluate("{absolute(\"/a//b/\")}"), Ok("/a/b".into()));
        assert_eq!(
            evaluate("{absolute(\"/..\")}"),
            Ok("/".into()),
            "no further up"
        );
        assert_eq!(evaluate("{absolute(\"/\")}"), Ok("/".into()));

        let here = std::env::current_dir().unwrap();
        let here = here.to_string_lossy();
        assert_eq!(evaluate("{absolute(\".\")}"), Ok(here.to_string()));
        let parent = std::path::Path::new(&*here).parent().unwrap();
        assert_eq!(
            evaluate("{absolute(\"./..\")}"),
            Ok(parent.to_string_lossy().into_owned())
        );
    }

    #[test]
    fn an_optional_argument_may_come_to_nothing() {
        let item = item(&[("path", Value::from("/x"))]);
        let vars = vars("");
        let optional =
            |source: &str| argument(source).evaluate_optional(&scope(Some(&item), &vars));

        assert_eq!(optional("{item.nothing}"), Ok(None));
        assert_eq!(optional("{item.path}"), Ok(Some("/x".into())));
        assert!(
            optional("{item.path + 1}").is_err(),
            "a mistake still is one"
        );
    }

    #[test]
    fn a_question_sees_how_many_items_it_is_about() {
        let item = item(&[("name", Value::from("alpha"))]);
        let vars = vars("");
        let ask = |source: &str, count| {
            let items = vec![item.clone(); count];
            Argument::question(source)
                .unwrap()
                .ask(&scope(Some(&item), &vars), &items)
        };

        assert_eq!(ask("Sure?", 1), Ok("Sure?".into()));
        assert_eq!(
            ask("{\"Remove \" + item.name + \"?\"}", 1),
            Ok("Remove alpha?".into())
        );
        assert_eq!(
            ask("{count == 1 ? item.name : string(count) + \" items\"}", 4),
            Ok("4 items".into())
        );
        assert!(ask("{item.nothing}", 1).unwrap_err().contains("no text"));
        // `count` is for questions, and a `with` has no use for it.
        let error = Argument::compile("{count}").unwrap_err();
        assert!(error.to_string().contains("no variable `count`"), "{error}");
    }

    #[test]
    fn a_question_sees_all_the_items_it_is_about() {
        let first = item(&[
            ("name", Value::from("alpha")),
            ("risk", Value::from("safe")),
        ]);
        let second = item(&[
            ("name", Value::from("beta")),
            ("risk", Value::from("changes")),
        ]);
        let vars = vars("");
        let question = Argument::question(
            "{items.exists(i, i.risk == \"changes\") ? string(count) + \" risky\" : \"safe\"}",
        )
        .unwrap();

        assert_eq!(
            question
                .ask(&scope(Some(&first), &vars), &[first.clone(), second])
                .unwrap(),
            "2 risky"
        );
        assert_eq!(
            question.ask(&scope(Some(&first), &vars), std::slice::from_ref(&first)),
            Ok("safe".into())
        );
        // A `with` still sees no `items`.
        let error = Argument::compile("{items}").unwrap_err();
        assert!(error.to_string().contains("no variable `items`"), "{error}");
    }

    #[test]
    fn ids_are_one_text_a_list_of_them_or_none() {
        let item = item(&[
            ("path", Value::from("/x")),
            ("tags", Value::from(vec!["a", "b"])),
        ]);
        let vars = vars("");
        let ids = |source: &str| argument(source).evaluate_ids(&scope(Some(&item), &vars));

        assert_eq!(ids("{item.path}"), Ok(vec!["/x".to_string()]));
        assert_eq!(ids("literal"), Ok(vec!["literal".to_string()]));
        assert_eq!(
            ids("{item.tags}"),
            Ok(vec!["a".to_string(), "b".to_string()])
        );
        assert_eq!(
            ids("{[item.path, 7]}"),
            Ok(vec!["/x".to_string(), "7".to_string()])
        );
        assert_eq!(ids("{item.nothing}"), Ok(vec![]));
        assert!(ids("{[[1]]}").unwrap_err().contains("IDs"));
        assert!(
            ids("{[item.nothing]}").is_err(),
            "a null among them is a mistake"
        );
    }
}
