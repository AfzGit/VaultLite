use super::*;
use serde_yaml::{Mapping, Value as Yaml};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Root {
    File,
    Note,
    Formula,
}

#[derive(Clone, Debug)]
enum Val {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    List(Vec<Val>),
    Map(BTreeMap<String, Val>),
    Root(Root),
}

fn yaml_number(value: &serde_yaml::Number) -> f64 {
    if let Some(value) = value.as_i64() {
        value as f64
    } else if let Some(value) = value.as_u64() {
        value as f64
    } else {
        value.as_f64().unwrap_or(0.0)
    }
}

fn val_from_yaml(value: &Yaml) -> Val {
    match value {
        Yaml::Null => Val::Null,
        Yaml::Bool(value) => Val::Bool(*value),
        Yaml::Number(value) => Val::Num(yaml_number(value)),
        Yaml::String(value) => Val::Str(value.clone()),
        Yaml::Sequence(values) => Val::List(values.iter().map(val_from_yaml).collect()),
        Yaml::Mapping(mapping) => Val::Map(
            mapping
                .iter()
                .filter_map(|(key, value)| {
                    key.as_str()
                        .map(|key| (key.to_string(), val_from_yaml(value)))
                })
                .collect(),
        ),
        _ => Val::Null,
    }
}

fn map_get<'a>(map: &'a BTreeMap<String, Val>, key: &str) -> Option<&'a Val> {
    map.get(key).or_else(|| {
        map.iter()
            .find(|(candidate, _)| candidate.eq_ignore_ascii_case(key))
            .map(|(_, value)| value)
    })
}

fn yaml_get<'a>(mapping: &'a Mapping, key: &str) -> Option<&'a Yaml> {
    mapping
        .iter()
        .find_map(|(candidate, value)| {
            candidate
                .as_str()
                .filter(|candidate| candidate == &key)
                .map(|_| value)
        })
        .or_else(|| {
            mapping.iter().find_map(|(candidate, value)| {
                candidate
                    .as_str()
                    .filter(|candidate| candidate.eq_ignore_ascii_case(key))
                    .map(|_| value)
            })
        })
}

fn truthy(value: &Val) -> bool {
    match value {
        Val::Null => false,
        Val::Bool(value) => *value,
        Val::Num(value) => *value != 0.0 && !value.is_nan(),
        Val::Str(value) => !value.is_empty(),
        Val::List(values) => !values.is_empty(),
        Val::Map(values) => !values.is_empty(),
        Val::Root(_) => true,
    }
}

fn format_val(value: &Val) -> String {
    match value {
        Val::Null | Val::Root(_) => String::new(),
        Val::Bool(value) => value.to_string(),
        Val::Num(value) => {
            if value.fract() == 0.0 && value.abs() < 1e15 {
                format!("{}", *value as i64)
            } else {
                let mut text = format!("{value:.6}");
                while text.contains('.') && text.ends_with('0') {
                    text.pop();
                }
                if text.ends_with('.') {
                    text.pop();
                }
                text
            }
        }
        Val::Str(value) => value.clone(),
        Val::List(values) => values
            .iter()
            .map(format_val)
            .filter(|value| !value.is_empty())
            .collect::<Vec<_>>()
            .join(", "),
        Val::Map(values) => format_map(values),
    }
}

fn format_map(values: &BTreeMap<String, Val>) -> String {
    values
        .iter()
        .map(|(key, value)| format!("{key}: {}", format_val(value)))
        .collect::<Vec<_>>()
        .join(", ")
}

fn values_equal(left: &Val, right: &Val) -> bool {
    match (left, right) {
        (Val::Null, Val::Null) => true,
        (Val::Bool(left), Val::Bool(right)) => left == right,
        (Val::Num(left), Val::Num(right)) => left == right,
        (Val::Str(left), Val::Str(right)) => left == right,
        (Val::Num(left), Val::Str(right)) | (Val::Str(right), Val::Num(left)) => {
            right.trim().parse::<f64>().ok() == Some(*left)
        }
        (Val::Null | Val::Bool(_) | Val::Root(_), _)
        | (_, Val::Null | Val::Bool(_) | Val::Root(_)) => false,
        (Val::List(left), Val::List(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right.iter())
                    .all(|(a, b)| values_equal(a, b))
        }
        (Val::Map(left), Val::Map(right)) => {
            left.len() == right.len()
                && left.iter().all(|(key, value)| {
                    right
                        .get(key)
                        .is_some_and(|other| values_equal(value, other))
                })
        }
        _ => false,
    }
}

fn value_rank(value: &Val) -> u8 {
    match value {
        Val::Null => 0,
        Val::Bool(_) => 1,
        Val::Num(_) => 2,
        Val::Str(_) => 3,
        Val::List(_) => 4,
        Val::Map(_) => 5,
        Val::Root(_) => 6,
    }
}

fn root_rank(root: Root) -> u8 {
    match root {
        Root::File => 0,
        Root::Note => 1,
        Root::Formula => 2,
    }
}

/// Strict total order over all runtime values. Cross-type values compare by
/// type rank; NaN is ordered deterministically via `f64::total_cmp`.
fn compare_values(left: &Val, right: &Val) -> std::cmp::Ordering {
    let rank = value_rank(left).cmp(&value_rank(right));
    if rank != std::cmp::Ordering::Equal {
        return rank;
    }
    match (left, right) {
        (Val::Null, Val::Null) => std::cmp::Ordering::Equal,
        (Val::Bool(left), Val::Bool(right)) => left.cmp(right),
        (Val::Num(left), Val::Num(right)) => left.total_cmp(right),
        (Val::Str(left), Val::Str(right)) => left
            .to_lowercase()
            .cmp(&right.to_lowercase())
            .then_with(|| left.cmp(right)),
        (Val::List(left), Val::List(right)) => compare_text_lists(left, right),
        (Val::Map(left), Val::Map(right)) => {
            let left_text = format_map(left);
            let right_text = format_map(right);
            left_text
                .to_lowercase()
                .cmp(&right_text.to_lowercase())
                .then_with(|| left_text.cmp(&right_text))
        }
        (Val::Root(left), Val::Root(right)) => root_rank(*left).cmp(&root_rank(*right)),
        _ => std::cmp::Ordering::Equal,
    }
}

fn compare_text_lists(left: &[Val], right: &[Val]) -> std::cmp::Ordering {
    left.len().cmp(&right.len()).then_with(|| {
        for (a, b) in left.iter().zip(right.iter()) {
            let ordering = compare_values(a, b);
            if ordering != std::cmp::Ordering::Equal {
                return ordering;
            }
        }
        std::cmp::Ordering::Equal
    })
}

fn iso_time(time: Option<SystemTime>) -> Val {
    let Some(time) = time else {
        return Val::Null;
    };
    let Ok(duration) = time.duration_since(std::time::UNIX_EPOCH) else {
        return Val::Null;
    };
    let (year, month, day, hour, minute, second) = utc_datetime(duration.as_secs());
    Val::Str(format!(
        "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}"
    ))
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Num(f64),
    Str(String),
    Ident(String),
    Op(String),
}

fn tokenize(source: &str) -> Result<Vec<Token>, String> {
    let chars: Vec<char> = source.chars().collect();
    let mut tokens = Vec::new();
    let mut index = 0usize;
    while index < chars.len() {
        let character = chars[index];
        if character.is_whitespace() {
            index += 1;
            continue;
        }
        if character.is_ascii_digit()
            || (character == '.'
                && chars
                    .get(index + 1)
                    .is_some_and(|next| next.is_ascii_digit()))
        {
            let start = index;
            index += 1;
            while index < chars.len() && (chars[index].is_ascii_digit() || chars[index] == '.') {
                index += 1;
            }
            if index < chars.len() && (chars[index] == 'e' || chars[index] == 'E') {
                index += 1;
                if index < chars.len() && (chars[index] == '+' || chars[index] == '-') {
                    index += 1;
                }
                while index < chars.len() && chars[index].is_ascii_digit() {
                    index += 1;
                }
            }
            let raw: String = chars[start..index].iter().collect();
            let value = raw
                .parse::<f64>()
                .map_err(|_| format!("Invalid number {raw}"))?;
            tokens.push(Token::Num(value));
            continue;
        }
        if character == '"' || character == '\'' {
            let quote = character;
            index += 1;
            let mut value = String::new();
            let mut closed = false;
            while index < chars.len() {
                let current = chars[index];
                if current == '\\' && index + 1 < chars.len() {
                    let next = chars[index + 1];
                    match next {
                        'n' => value.push('\n'),
                        'r' => value.push('\r'),
                        't' => value.push('\t'),
                        other => value.push(other),
                    }
                    index += 2;
                } else if current == quote {
                    index += 1;
                    closed = true;
                    break;
                } else {
                    value.push(current);
                    index += 1;
                }
            }
            if !closed {
                return Err("Unterminated string".into());
            }
            tokens.push(Token::Str(value));
            continue;
        }
        if character.is_alphabetic() || character == '_' || character == '$' {
            let start = index;
            index += 1;
            while index < chars.len()
                && (chars[index].is_alphanumeric() || matches!(chars[index], '_' | '$'))
            {
                index += 1;
            }
            let raw: String = chars[start..index].iter().collect();
            tokens.push(Token::Ident(raw));
            continue;
        }
        let two: String = chars[index..(index + 2).min(chars.len())].iter().collect();
        if matches!(two.as_str(), "==" | "!=" | ">=" | "<=" | "&&" | "||" | "=~") {
            tokens.push(Token::Op(two));
            index += 2;
            continue;
        }
        if matches!(
            character,
            '!' | '>'
                | '<'
                | '+'
                | '-'
                | '*'
                | '/'
                | '%'
                | '('
                | ')'
                | '['
                | ']'
                | '.'
                | ','
                | '?'
                | ':'
                | '='
                | '&'
                | '|'
        ) {
            tokens.push(Token::Op(character.to_string()));
            index += 1;
            continue;
        }
        return Err(format!("Unexpected character {character:?}"));
    }
    Ok(tokens)
}

#[derive(Clone, Debug)]
enum Expr {
    Literal(Val),
    Root(Root),
    Ident(String),
    Member {
        base: Box<Expr>,
        key: String,
    },
    Index {
        base: Box<Expr>,
        key: Box<Expr>,
    },
    Call {
        name: String,
        args: Vec<Expr>,
    },
    Method {
        base: Box<Expr>,
        name: String,
        args: Vec<Expr>,
    },
    Unary {
        op: String,
        value: Box<Expr>,
    },
    Binary {
        op: String,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Ternary {
        condition: Box<Expr>,
        yes: Box<Expr>,
        no: Box<Expr>,
    },
}

struct ExpressionParser {
    tokens: Vec<Token>,
    index: usize,
    depth: usize,
}

impl ExpressionParser {
    fn new(source: &str) -> Result<Self, String> {
        Ok(Self {
            tokens: tokenize(source)?,
            index: 0,
            depth: 0,
        })
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.index)
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.index).cloned();
        if token.is_some() {
            self.index += 1;
        }
        token
    }

    fn eat_op(&mut self, op: &str) -> bool {
        if matches!(self.peek(), Some(Token::Op(current)) if current == op) {
            self.index += 1;
            true
        } else {
            false
        }
    }

    fn parse(mut self) -> Result<Expr, String> {
        let expression = self.parse_ternary()?;
        if self.index < self.tokens.len() {
            return Err("Unexpected trailing expression".into());
        }
        Ok(expression)
    }

    fn enter(&mut self) -> Result<(), String> {
        self.depth += 1;
        if self.depth > 64 {
            Err("Expression is nested too deeply".into())
        } else {
            Ok(())
        }
    }

    fn leave(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    fn parse_ternary(&mut self) -> Result<Expr, String> {
        self.enter()?;
        let result = (|| {
            let condition = self.parse_or()?;
            if self.eat_op("?") {
                let yes = self.parse_ternary()?;
                if !self.eat_op(":") {
                    return Err("Expected ':' in conditional expression".into());
                }
                let no = self.parse_ternary()?;
                Ok(Expr::Ternary {
                    condition: Box::new(condition),
                    yes: Box::new(yes),
                    no: Box::new(no),
                })
            } else {
                Ok(condition)
            }
        })();
        self.leave();
        result
    }

    fn parse_or(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_and()?;
        while self.eat_op("||") || self.eat_op("|") {
            let right = self.parse_and()?;
            left = Expr::Binary {
                op: "||".into(),
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_and(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_equality()?;
        while self.eat_op("&&") || self.eat_op("&") {
            let right = self.parse_equality()?;
            left = Expr::Binary {
                op: "&&".into(),
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_equality(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_comparison()?;
        loop {
            let op = if self.eat_op("==") || self.eat_op("=") {
                "=="
            } else if self.eat_op("!=") {
                "!="
            } else if self.eat_op("=~") {
                "=~"
            } else {
                break;
            };
            let right = self.parse_comparison()?;
            left = Expr::Binary {
                op: op.into(),
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_comparison(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_additive()?;
        loop {
            let op = if self.eat_op(">=") {
                ">="
            } else if self.eat_op("<=") {
                "<="
            } else if self.eat_op(">") {
                ">"
            } else if self.eat_op("<") {
                "<"
            } else {
                break;
            };
            let right = self.parse_additive()?;
            left = Expr::Binary {
                op: op.into(),
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_additive(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_multiplicative()?;
        loop {
            let op = if self.eat_op("+") {
                "+"
            } else if self.eat_op("-") {
                "-"
            } else {
                break;
            };
            let right = self.parse_multiplicative()?;
            left = Expr::Binary {
                op: op.into(),
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_multiplicative(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_unary()?;
        loop {
            let op = if self.eat_op("*") {
                "*"
            } else if self.eat_op("/") {
                "/"
            } else if self.eat_op("%") {
                "%"
            } else {
                break;
            };
            let right = self.parse_unary()?;
            left = Expr::Binary {
                op: op.into(),
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<Expr, String> {
        if let Some(op) = match self.peek() {
            Some(Token::Op(op)) if matches!(op.as_str(), "!" | "-" | "+") => Some(op.clone()),
            _ => None,
        } {
            self.index += 1;
            self.enter()?;
            let value = self.parse_unary();
            self.leave();
            return Ok(Expr::Unary {
                op,
                value: Box::new(value?),
            });
        }
        self.parse_postfix()
    }

    fn parse_postfix(&mut self) -> Result<Expr, String> {
        self.enter()?;
        let mut expression = self.parse_primary()?;
        loop {
            if self.eat_op(".") {
                let name = match self.next() {
                    Some(Token::Ident(name)) => name,
                    _ => return Err("Expected property name after '.'".into()),
                };
                if matches!(self.peek(), Some(Token::Op(op)) if op == "(") {
                    let args = self.parse_arguments()?;
                    expression = Expr::Method {
                        base: Box::new(expression),
                        name,
                        args,
                    };
                } else {
                    expression = Expr::Member {
                        base: Box::new(expression),
                        key: name,
                    };
                }
                continue;
            }
            if self.eat_op("[") {
                let key = self.parse_ternary()?;
                if !self.eat_op("]") {
                    return Err("Expected ']'".into());
                }
                expression = Expr::Index {
                    base: Box::new(expression),
                    key: Box::new(key),
                };
                continue;
            }
            if self.eat_op("(") {
                let mut args = Vec::new();
                if !self.eat_op(")") {
                    loop {
                        args.push(self.parse_ternary()?);
                        if self.eat_op(")") {
                            break;
                        }
                        if !self.eat_op(",") {
                            return Err("Expected ',' or ')'".into());
                        }
                    }
                }
                let Expr::Ident(name) = expression else {
                    return Err("Only named functions can be called".into());
                };
                expression = Expr::Call { name, args };
                continue;
            }
            break;
        }
        self.leave();
        Ok(expression)
    }

    fn parse_arguments(&mut self) -> Result<Vec<Expr>, String> {
        if !self.eat_op("(") {
            return Err("Expected '('".into());
        }
        let mut args = Vec::new();
        if !self.eat_op(")") {
            loop {
                args.push(self.parse_ternary()?);
                if self.eat_op(")") {
                    break;
                }
                if !self.eat_op(",") {
                    return Err("Expected ',' or ')'".into());
                }
            }
        }
        Ok(args)
    }

    fn parse_primary(&mut self) -> Result<Expr, String> {
        match self.next() {
            Some(Token::Num(value)) => Ok(Expr::Literal(Val::Num(value))),
            Some(Token::Str(value)) => Ok(Expr::Literal(Val::Str(value))),
            Some(Token::Ident(name)) => {
                let lower = name.to_ascii_lowercase();
                match lower.as_str() {
                    "true" => Ok(Expr::Literal(Val::Bool(true))),
                    "false" => Ok(Expr::Literal(Val::Bool(false))),
                    "null" | "none" => Ok(Expr::Literal(Val::Null)),
                    "file" => Ok(Expr::Root(Root::File)),
                    "note" => Ok(Expr::Root(Root::Note)),
                    "formula" => Ok(Expr::Root(Root::Formula)),
                    _ => Ok(Expr::Ident(name)),
                }
            }
            Some(Token::Op(op)) if op == "(" => {
                let value = self.parse_ternary()?;
                if !self.eat_op(")") {
                    return Err("Expected ')'".into());
                }
                Ok(value)
            }
            Some(Token::Op(op)) => Err(format!("Unexpected operator {op}")),
            None => Err("Unexpected end of expression".into()),
        }
    }
}

fn parse_expression(source: &str) -> Result<Expr, String> {
    ExpressionParser::new(source)?.parse()
}

fn normalize_query_tag(raw: &str) -> String {
    raw.trim()
        .trim_start_matches('#')
        .trim_matches('/')
        .to_lowercase()
}

struct BaseRow {
    file_index: usize,
    path: PathBuf,
    relative: String,
    folder: String,
    label: String,
    target: &'static str,
    len: u64,
    modified: Option<SystemTime>,
    values: Arc<Mapping>,
    tags: Arc<Vec<String>>,
}

fn empty_mapping() -> Arc<Mapping> {
    static EMPTY: OnceLock<Arc<Mapping>> = OnceLock::new();
    EMPTY.get_or_init(|| Arc::new(Mapping::new())).clone()
}

fn row_href(row: &BaseRow) -> String {
    format!("/{}/{}", content_route(&row.path), url_path(&row.relative))
}

struct EvalContext<'a> {
    root: &'a Path,
    row: &'a BaseRow,
    snapshot: &'a VaultSnapshot,
    formulas: &'a HashMap<String, Expr>,
    formula_cache: HashMap<String, Result<Val, String>>,
    formula_stack: HashSet<String>,
    formula_depth: usize,
    eval_depth: usize,
    warnings: &'a mut Vec<String>,
}

impl<'a> EvalContext<'a> {
    fn warn(&mut self, message: impl Into<String>) {
        let message = message.into();
        if self.warnings.len() < 12 && !self.warnings.contains(&message) {
            self.warnings.push(message);
        }
    }

    fn note_property(&self, name: &str) -> Val {
        yaml_get(&self.row.values, name)
            .map(val_from_yaml)
            .unwrap_or(Val::Null)
    }

    fn formula_value(&mut self, name: &str) -> Result<Val, String> {
        let key = name.to_ascii_lowercase();
        if let Some(value) = self.formula_cache.get(&key) {
            return value.clone();
        }
        if self.formula_stack.contains(&key) {
            return Err(format!("Recursive formula: {name}"));
        }
        let Some(expression) = self.formulas.get(&key) else {
            return Ok(Val::Null);
        };
        if self.formula_depth >= 64 {
            return Err(format!("Formula nesting too deep: {name}"));
        }
        self.formula_stack.insert(key.clone());
        self.formula_depth += 1;
        let result = self.eval(expression);
        self.formula_depth -= 1;
        self.formula_stack.remove(&key);
        self.formula_cache.insert(key, result.clone());
        result
    }

    fn file_property(&mut self, name: &str) -> Val {
        match name.to_ascii_lowercase().as_str() {
            "name" => Val::Str(self.row.label.clone()),
            "basename" => Val::Str(
                self.row
                    .path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_string(),
            ),
            "path" => Val::Str(self.row.relative.clone()),
            "folder" => Val::Str(self.row.folder.clone()),
            "ext" => Val::Str(
                self.row
                    .path
                    .extension()
                    .and_then(|value| value.to_str())
                    .unwrap_or("")
                    .to_string(),
            ),
            "size" => Val::Num(self.row.len as f64),
            "mtime" => iso_time(self.row.modified),
            "ctime" => iso_time(
                fs::metadata(&self.row.path)
                    .ok()
                    .and_then(|metadata| metadata.created().ok()),
            ),
            "frontmatter" => {
                let mut map = BTreeMap::new();
                for (key, value) in self.row.values.iter() {
                    if let Some(key) = key.as_str() {
                        map.insert(key.to_string(), val_from_yaml(value));
                    }
                }
                Val::Map(map)
            }
            "tags" | "etags" => Val::List(
                self.row
                    .tags
                    .iter()
                    .map(|tag| Val::Str(tag.clone()))
                    .collect(),
            ),
            "links" => Val::List(
                self.snapshot
                    .by_source
                    .get(&self.row.file_index)
                    .map(|targets| {
                        targets
                            .iter()
                            .filter_map(|index| self.snapshot.index.files.get(*index))
                            .map(|path| {
                                Val::Str(
                                    path.strip_prefix(self.root)
                                        .map(normalized_rel)
                                        .unwrap_or_else(|_| normalized_rel(path)),
                                )
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
            ),
            _ => Val::Null,
        }
    }

    fn root_member(&mut self, root: Root, key: &str) -> Result<Val, String> {
        match root {
            Root::File => Ok(self.file_property(key)),
            Root::Note => Ok(self.note_property(key)),
            Root::Formula => self.formula_value(key),
        }
    }

    fn member(&mut self, base: Val, key: &str) -> Result<Val, String> {
        match base {
            Val::Root(root) => self.root_member(root, key),
            Val::Map(map) => Ok(map_get(&map, key).cloned().unwrap_or(Val::Null)),
            Val::Str(value) if key.eq_ignore_ascii_case("length") => {
                Ok(Val::Num(value.chars().count() as f64))
            }
            Val::List(values) if key.eq_ignore_ascii_case("length") => {
                Ok(Val::Num(values.len() as f64))
            }
            _ => Ok(Val::Null),
        }
    }

    fn method(&mut self, base: Val, name: &str, args: Vec<Val>) -> Result<Val, String> {
        let lower = name.to_ascii_lowercase();
        if matches!(base, Val::Root(Root::File)) {
            return match lower.as_str() {
                "hastag" => {
                    let wanted = args.first().map(format_val).unwrap_or_default();
                    let wanted = normalize_query_tag(&wanted);
                    let matched = self
                        .row
                        .tags
                        .iter()
                        .any(|tag| tag == &wanted || tag.starts_with(&format!("{wanted}/")));
                    Ok(Val::Bool(matched))
                }
                "infolder" => {
                    let folder = args
                        .first()
                        .map(format_val)
                        .unwrap_or_default()
                        .trim_matches('/')
                        .replace('\\', "/")
                        .to_lowercase();
                    let path = self.row.relative.replace('\\', "/").to_lowercase();
                    let matched = if folder.is_empty() {
                        true
                    } else {
                        path == folder || path.starts_with(&format!("{folder}/"))
                    };
                    Ok(Val::Bool(matched))
                }
                "hasproperty" => {
                    let wanted = args.first().map(format_val).unwrap_or_default();
                    Ok(Val::Bool(yaml_get(&self.row.values, &wanted).is_some()))
                }
                "haslink" => {
                    let wanted = args
                        .first()
                        .map(format_val)
                        .unwrap_or_default()
                        .to_lowercase();
                    let mut matched = false;
                    if let Some(targets) = self.snapshot.by_source.get(&self.row.file_index) {
                        for index in targets {
                            let Some(path) = self.snapshot.index.files.get(*index) else {
                                continue;
                            };
                            let relative = path
                                .strip_prefix(self.root)
                                .map(normalized_rel)
                                .unwrap_or_else(|_| normalized_rel(path))
                                .to_lowercase();
                            let title = stem_title(path).to_lowercase();
                            let without_ext = relative
                                .strip_suffix(".markdown")
                                .or_else(|| relative.strip_suffix(".md"))
                                .unwrap_or(&relative);
                            let wanted_trimmed = wanted.trim_end_matches(".md");
                            if relative == wanted
                                || without_ext == wanted_trimmed
                                || title == wanted_trimmed
                                || format_val(&Val::Str(relative)).contains(&wanted)
                            {
                                matched = true;
                                break;
                            }
                        }
                    }
                    Ok(Val::Bool(matched))
                }
                _ => Ok(Val::Null),
            };
        }
        match base {
            Val::Str(value) => match lower.as_str() {
                "contains" => Ok(Val::Bool(
                    value.contains(&args.first().map(format_val).unwrap_or_default()),
                )),
                "startswith" => Ok(Val::Bool(
                    value.starts_with(&args.first().map(format_val).unwrap_or_default()),
                )),
                "endswith" => Ok(Val::Bool(
                    value.ends_with(&args.first().map(format_val).unwrap_or_default()),
                )),
                "tolowercase" | "lower" => Ok(Val::Str(value.to_lowercase())),
                "touppercase" | "upper" => Ok(Val::Str(value.to_uppercase())),
                "trim" => Ok(Val::Str(value.trim().to_string())),
                "isempty" => Ok(Val::Bool(value.is_empty())),
                "length" => Ok(Val::Num(value.chars().count() as f64)),
                "split" => {
                    let separator = args.first().map(format_val).unwrap_or_default();
                    Ok(Val::List(
                        value
                            .split(&separator)
                            .map(|part| Val::Str(part.to_string()))
                            .collect(),
                    ))
                }
                "replace" => {
                    let from = args.first().map(format_val).unwrap_or_default();
                    let to = args.get(1).map(format_val).unwrap_or_default();
                    Ok(Val::Str(value.replace(&from, &to)))
                }
                _ => Ok(Val::Null),
            },
            Val::List(values) => match lower.as_str() {
                "contains" => {
                    let wanted = args.first().cloned().unwrap_or(Val::Null);
                    Ok(Val::Bool(
                        values.iter().any(|value| values_equal(value, &wanted)),
                    ))
                }
                "isempty" => Ok(Val::Bool(values.is_empty())),
                "length" => Ok(Val::Num(values.len() as f64)),
                "join" => {
                    let separator = args.first().map(format_val).unwrap_or_default();
                    Ok(Val::Str(
                        values
                            .iter()
                            .map(format_val)
                            .collect::<Vec<_>>()
                            .join(&separator),
                    ))
                }
                "sort" => {
                    let mut sorted = values;
                    sorted.sort_by(compare_values);
                    Ok(Val::List(sorted))
                }
                _ => Ok(Val::Null),
            },
            Val::Num(value) => match lower.as_str() {
                "round" => {
                    let digits = args.first().map(|value| match value {
                        Val::Num(value) => *value as i32,
                        _ => 0,
                    });
                    let factor = 10f64.powi(digits.unwrap_or(0));
                    Ok(Val::Num((value * factor).round() / factor))
                }
                "floor" => Ok(Val::Num(value.floor())),
                "ceil" => Ok(Val::Num(value.ceil())),
                "abs" => Ok(Val::Num(value.abs())),
                _ => Ok(Val::Null),
            },
            _ => Ok(Val::Null),
        }
    }

    fn index(&mut self, base: Val, key: Val) -> Result<Val, String> {
        match base {
            Val::List(values) => {
                let index = match key {
                    Val::Num(value) => value as isize,
                    Val::Str(value) => value.trim().parse::<isize>().unwrap_or(-1),
                    _ => -1,
                };
                let resolved = if index < 0 {
                    values.len() as isize + index
                } else {
                    index
                };
                Ok(if resolved >= 0 {
                    values.get(resolved as usize).cloned().unwrap_or(Val::Null)
                } else {
                    Val::Null
                })
            }
            Val::Map(map) => {
                let key = format_val(&key);
                Ok(map_get(&map, &key).cloned().unwrap_or(Val::Null))
            }
            Val::Str(value) => {
                let index = match key {
                    Val::Num(value) => value as isize,
                    Val::Str(value) => value.trim().parse::<isize>().unwrap_or(-1),
                    _ => -1,
                };
                let chars: Vec<char> = value.chars().collect();
                let resolved = if index < 0 {
                    chars.len() as isize + index
                } else {
                    index
                };
                Ok(if resolved >= 0 {
                    chars
                        .get(resolved as usize)
                        .map(|character| Val::Str(character.to_string()))
                        .unwrap_or(Val::Null)
                } else {
                    Val::Null
                })
            }
            Val::Root(root) => {
                let key = format_val(&key);
                self.root_member(root, &key)
            }
            _ => Ok(Val::Null),
        }
    }

    fn call(&mut self, name: &str, args: Vec<Expr>) -> Result<Val, String> {
        let lower = name.to_ascii_lowercase();
        if lower == "if" {
            if args.len() != 3 {
                return Err("if() expects three arguments".into());
            }
            let condition = self.eval(&args[0])?;
            return if truthy(&condition) {
                self.eval(&args[1])
            } else {
                self.eval(&args[2])
            };
        }
        let values = args
            .iter()
            .map(|argument| self.eval(argument))
            .collect::<Result<Vec<_>, _>>()?;
        match lower.as_str() {
            "number" => match values.first().cloned().unwrap_or(Val::Null) {
                Val::Num(value) => Ok(Val::Num(value)),
                Val::Bool(value) => Ok(Val::Num(if value { 1.0 } else { 0.0 })),
                Val::Str(value) => Ok(Val::Num(value.trim().parse().unwrap_or(0.0))),
                _ => Ok(Val::Num(0.0)),
            },
            "string" => Ok(Val::Str(values.first().map(format_val).unwrap_or_default())),
            "bool" => Ok(Val::Bool(values.first().map(truthy).unwrap_or(false))),
            "list" => Ok(match values.into_iter().next().unwrap_or(Val::Null) {
                Val::List(values) => Val::List(values),
                Val::Null => Val::List(Vec::new()),
                value => Val::List(vec![value]),
            }),
            "date" => Ok(Val::Str(values.first().map(format_val).unwrap_or_default())),
            "now" => Ok(iso_time(Some(SystemTime::now()))),
            "today" => {
                let value = iso_time(Some(SystemTime::now()));
                Ok(match value {
                    Val::Str(text) => Val::Str(text.chars().take(10).collect()),
                    _ => Val::Null,
                })
            }
            "min" | "max" => {
                let mut items = values;
                if items.len() == 1 {
                    if let Val::List(list) = items.remove(0) {
                        items = list;
                    }
                }
                let result = items.into_iter().reduce(|left, right| {
                    let ordering = compare_values(&left, &right);
                    if (lower == "min" && ordering == std::cmp::Ordering::Less)
                        || (lower == "max" && ordering == std::cmp::Ordering::Greater)
                    {
                        left
                    } else {
                        right
                    }
                });
                Ok(result.unwrap_or(Val::Null))
            }
            "abs" | "round" | "floor" | "ceil" => match values.first().cloned() {
                Some(Val::Num(value)) => match lower.as_str() {
                    "abs" => Ok(Val::Num(value.abs())),
                    "round" => Ok(Val::Num(value.round())),
                    "floor" => Ok(Val::Num(value.floor())),
                    _ => Ok(Val::Num(value.ceil())),
                },
                _ => Ok(Val::Num(0.0)),
            },
            "contains" => Ok(Val::Bool(
                values
                    .first()
                    .map(|value| {
                        let needle = format_val(&values.get(1).cloned().unwrap_or(Val::Null));
                        match value {
                            Val::List(items) => items.iter().any(|item| {
                                format_val(item).to_lowercase() == needle.to_lowercase()
                            }),
                            _ => format_val(value)
                                .to_lowercase()
                                .contains(&needle.to_lowercase()),
                        }
                    })
                    .unwrap_or(false),
            )),
            "startswith" => Ok(Val::Bool(
                format_val(&values.first().cloned().unwrap_or(Val::Null))
                    .starts_with(&format_val(&values.get(1).cloned().unwrap_or(Val::Null))),
            )),
            "endswith" => Ok(Val::Bool(
                format_val(&values.first().cloned().unwrap_or(Val::Null))
                    .ends_with(&format_val(&values.get(1).cloned().unwrap_or(Val::Null))),
            )),
            "isempty" => Ok(Val::Bool(
                values.first().map(|value| !truthy(value)).unwrap_or(true),
            )),
            _ => Err(format!("Unknown function {name}()")),
        }
    }

    fn eval(&mut self, expression: &Expr) -> Result<Val, String> {
        if self.eval_depth >= 128 {
            return Err("Expression is nested too deeply".into());
        }
        self.eval_depth += 1;
        let result = self.eval_inner(expression);
        self.eval_depth -= 1;
        result
    }

    fn eval_inner(&mut self, expression: &Expr) -> Result<Val, String> {
        match expression {
            Expr::Literal(value) => Ok(value.clone()),
            Expr::Root(root) => Ok(Val::Root(*root)),
            Expr::Ident(name) => {
                let key = name.to_ascii_lowercase();
                if self.formulas.contains_key(&key) {
                    self.formula_value(name)
                } else {
                    Ok(self.note_property(name))
                }
            }
            Expr::Member { base, key } => {
                let base = self.eval(base)?;
                self.member(base, key)
            }
            Expr::Index { base, key } => {
                let base = self.eval(base)?;
                let key = self.eval(key)?;
                self.index(base, key)
            }
            Expr::Call { name, args } => self.call(name, args.clone()),
            Expr::Method { base, name, args } => {
                let base = self.eval(base)?;
                let args = args
                    .iter()
                    .map(|argument| self.eval(argument))
                    .collect::<Result<Vec<_>, _>>()?;
                self.method(base, name, args)
            }
            Expr::Unary { op, value } => {
                let value = self.eval(value)?;
                match op.as_str() {
                    "!" => Ok(Val::Bool(!truthy(&value))),
                    "-" => Ok(Val::Num(-match value {
                        Val::Num(value) => value,
                        Val::Str(value) => value.trim().parse().unwrap_or(0.0),
                        _ => 0.0,
                    })),
                    "+" => Ok(Val::Num(match value {
                        Val::Num(value) => value,
                        Val::Str(value) => value.trim().parse().unwrap_or(0.0),
                        _ => 0.0,
                    })),
                    _ => Ok(Val::Null),
                }
            }
            Expr::Binary { op, left, right } => {
                if op == "&&" {
                    let left = self.eval(left)?;
                    if !truthy(&left) {
                        return Ok(Val::Bool(false));
                    }
                    let right = self.eval(right)?;
                    return Ok(Val::Bool(truthy(&right)));
                }
                if op == "||" {
                    let left = self.eval(left)?;
                    if truthy(&left) {
                        return Ok(Val::Bool(true));
                    }
                    let right = self.eval(right)?;
                    return Ok(Val::Bool(truthy(&right)));
                }
                let left = self.eval(left)?;
                let right = self.eval(right)?;
                match op.as_str() {
                    "==" => Ok(Val::Bool(values_equal(&left, &right))),
                    "!=" => Ok(Val::Bool(!values_equal(&left, &right))),
                    "=~" => Ok(Val::Bool(
                        format_val(&left)
                            .to_lowercase()
                            .contains(&format_val(&right).to_lowercase()),
                    )),
                    ">" | ">=" | "<" | "<=" => {
                        let ordering = compare_values(&left, &right);
                        Ok(Val::Bool(match op.as_str() {
                            ">" => ordering == std::cmp::Ordering::Greater,
                            ">=" => ordering != std::cmp::Ordering::Less,
                            "<" => ordering == std::cmp::Ordering::Less,
                            _ => ordering != std::cmp::Ordering::Greater,
                        }))
                    }
                    "+" => {
                        if matches!(left, Val::Num(_)) && matches!(right, Val::Num(_)) {
                            let left = match left {
                                Val::Num(value) => value,
                                _ => 0.0,
                            };
                            let right = match right {
                                Val::Num(value) => value,
                                _ => 0.0,
                            };
                            Ok(Val::Num(left + right))
                        } else {
                            Ok(Val::Str(format!(
                                "{}{}",
                                format_val(&left),
                                format_val(&right)
                            )))
                        }
                    }
                    "-" | "*" | "/" | "%" => {
                        let number = |value: &Val| match value {
                            Val::Num(value) => *value,
                            Val::Str(value) => value.trim().parse().unwrap_or(0.0),
                            Val::Bool(value) => {
                                if *value {
                                    1.0
                                } else {
                                    0.0
                                }
                            }
                            _ => 0.0,
                        };
                        let left = number(&left);
                        let right = number(&right);
                        let value = match op.as_str() {
                            "-" => left - right,
                            "*" => left * right,
                            "/" => {
                                if right == 0.0 {
                                    return Err("Division by zero".into());
                                }
                                left / right
                            }
                            _ => {
                                if right == 0.0 {
                                    return Err("Division by zero".into());
                                }
                                left % right
                            }
                        };
                        Ok(Val::Num(value))
                    }
                    _ => Ok(Val::Null),
                }
            }
            Expr::Ternary { condition, yes, no } => {
                let condition = self.eval(condition)?;
                if truthy(&condition) {
                    self.eval(yes)
                } else {
                    self.eval(no)
                }
            }
        }
    }
}

#[derive(Clone)]
enum FilterNode {
    True,
    False,
    Expression(Expr),
    All(Vec<FilterNode>),
    Any(Vec<FilterNode>),
    Not(Box<FilterNode>),
}

impl FilterNode {
    fn is_true(&self) -> bool {
        match self {
            FilterNode::True => true,
            FilterNode::All(children) => children.iter().all(FilterNode::is_true),
            _ => false,
        }
    }
}

fn compile_filter(value: Option<&Yaml>, warnings: &mut Vec<String>) -> FilterNode {
    let Some(value) = value else {
        return FilterNode::True;
    };
    match value {
        Yaml::Null => FilterNode::True,
        Yaml::Bool(value) => {
            if *value {
                FilterNode::True
            } else {
                FilterNode::False
            }
        }
        Yaml::String(source) => match parse_expression(source) {
            Ok(expression) => FilterNode::Expression(expression),
            Err(error) => {
                warnings.push(format!("Invalid filter expression '{source}': {error}"));
                FilterNode::False
            }
        },
        Yaml::Sequence(values) => FilterNode::All(
            values
                .iter()
                .map(|value| compile_filter(Some(value), warnings))
                .collect(),
        ),
        Yaml::Mapping(mapping) => {
            if let Some(value) = yaml_get(mapping, "and") {
                let children = value
                    .as_sequence()
                    .map(|values| {
                        values
                            .iter()
                            .map(|value| compile_filter(Some(value), warnings))
                            .collect()
                    })
                    .unwrap_or_else(|| vec![compile_filter(Some(value), warnings)]);
                FilterNode::All(children)
            } else if let Some(value) = yaml_get(mapping, "or") {
                let children = value
                    .as_sequence()
                    .map(|values| {
                        values
                            .iter()
                            .map(|value| compile_filter(Some(value), warnings))
                            .collect()
                    })
                    .unwrap_or_else(|| vec![compile_filter(Some(value), warnings)]);
                FilterNode::Any(children)
            } else if let Some(value) = yaml_get(mapping, "not") {
                FilterNode::Not(Box::new(compile_filter(Some(value), warnings)))
            } else {
                FilterNode::True
            }
        }
        _ => FilterNode::True,
    }
}

fn filter_matches(
    filter: &FilterNode,
    root: &Path,
    snapshot: &VaultSnapshot,
    formulas: &HashMap<String, Expr>,
    row: &BaseRow,
    warnings: &mut Vec<String>,
) -> bool {
    match filter {
        FilterNode::True => true,
        FilterNode::False => false,
        FilterNode::All(children) => children
            .iter()
            .all(|child| filter_matches(child, root, snapshot, formulas, row, warnings)),
        FilterNode::Any(children) => children
            .iter()
            .any(|child| filter_matches(child, root, snapshot, formulas, row, warnings)),
        FilterNode::Not(child) => !filter_matches(child, root, snapshot, formulas, row, warnings),
        FilterNode::Expression(expression) => {
            let mut context = EvalContext {
                root,
                row,
                snapshot,
                formulas,
                formula_cache: HashMap::new(),
                formula_stack: HashSet::new(),
                formula_depth: 0,
                eval_depth: 0,
                warnings,
            };
            match context.eval(expression) {
                Ok(value) => truthy(&value),
                Err(error) => {
                    context.warn(format!("Filter error: {error}"));
                    false
                }
            }
        }
    }
}

fn eval_expression_for_row(
    expression: &Option<Expr>,
    root: &Path,
    row: &BaseRow,
    snapshot: &VaultSnapshot,
    formulas: &HashMap<String, Expr>,
    warnings: &mut Vec<String>,
) -> Option<Result<Val, String>> {
    let expression = expression.as_ref()?;
    let mut context = EvalContext {
        root,
        row,
        snapshot,
        formulas,
        formula_cache: HashMap::new(),
        formula_stack: HashSet::new(),
        formula_depth: 0,
        eval_depth: 0,
        warnings,
    };
    let result = context.eval(expression);
    if let Err(error) = &result {
        context.warn(format!("Evaluation error: {error}"));
    }
    Some(result)
}

fn compile_field(source: &str, warnings: &mut Vec<String>) -> Option<Expr> {
    match parse_expression(source) {
        Ok(expression) => Some(expression),
        Err(error) => {
            warnings.push(format!("Invalid property expression '{source}': {error}"));
            None
        }
    }
}

fn yaml_string<'a>(value: Option<&'a Yaml>, key: &str) -> Option<&'a str> {
    value
        .and_then(|value| yaml_get(value.as_mapping()?, key))
        .and_then(Yaml::as_str)
}

fn property_display_name(base: &Yaml, field: &str) -> String {
    if let Some(properties) = base.get("properties").and_then(Yaml::as_mapping) {
        if let Some(property) = yaml_get(properties, field) {
            if let Some(name) = property
                .as_mapping()
                .and_then(|mapping| yaml_get(mapping, "displayName"))
                .and_then(Yaml::as_str)
            {
                return name.to_string();
            }
            if let Some(name) = property.as_str() {
                return name.to_string();
            }
        }
    }
    field
        .strip_prefix("note.")
        .or_else(|| field.strip_prefix("formula."))
        .unwrap_or(field)
        .to_string()
}

fn render_cell_value(value: &Val) -> String {
    match value {
        Val::List(values) => values
            .iter()
            .map(|value| {
                format!(
                    "<span class=\"base-pill\">{}</span>",
                    esc(&format_val(value))
                )
            })
            .collect::<Vec<_>>()
            .join(" "),
        _ => esc(&format_val(value)),
    }
}

fn sorted_rows(
    mut rows: Vec<BaseRow>,
    sort_specs: &[(Option<Expr>, bool)],
    root: &Path,
    snapshot: &VaultSnapshot,
    formulas: &HashMap<String, Expr>,
    warnings: &mut Vec<String>,
) -> Vec<BaseRow> {
    if sort_specs.is_empty() {
        return rows;
    }
    let mut keyed: Vec<(BaseRow, Vec<Val>)> = rows
        .drain(..)
        .map(|row| {
            let keys = sort_specs
                .iter()
                .map(|(expression, _)| {
                    eval_expression_for_row(expression, root, &row, snapshot, formulas, warnings)
                        .and_then(Result::ok)
                        .unwrap_or(Val::Null)
                })
                .collect();
            (row, keys)
        })
        .collect();
    keyed.sort_by(|left, right| {
        for (index, (_, descending)) in sort_specs.iter().enumerate() {
            let ordering = compare_values(&left.1[index], &right.1[index]);
            if ordering != std::cmp::Ordering::Equal {
                return if *descending {
                    ordering.reverse()
                } else {
                    ordering
                };
            }
        }
        left.0.relative.cmp(&right.0.relative)
    });
    keyed.into_iter().map(|(row, _)| row).collect()
}

fn render_base_table(
    rows: &[BaseRow],
    fields: &[(String, Option<Expr>, String)],
    base: &Yaml,
    root: &Path,
    snapshot: &VaultSnapshot,
    formulas: &HashMap<String, Expr>,
    warnings: &mut Vec<String>,
) -> String {
    let mut output =
        String::from("<div style=\"overflow-x:auto\"><table class=\"base-table\"><thead><tr>");
    for (field, _, label) in fields {
        let _ = field;
        let _ = write!(output, "<th>{}</th>", esc(label));
    }
    output.push_str("</tr></thead><tbody>");
    for row in rows {
        output.push_str("<tr>");
        for (column_index, (field, expression, _)) in fields.iter().enumerate() {
            let value =
                eval_expression_for_row(expression, root, row, snapshot, formulas, warnings)
                    .and_then(Result::ok)
                    .unwrap_or(Val::Null);
            let rendered = render_cell_value(&value);
            if field == "file.name" || column_index == 0 {
                let label = if rendered.is_empty() {
                    esc(&row.path.file_name().unwrap_or_default().to_string_lossy())
                } else {
                    rendered
                };
                let _ = write!(
                    output,
                    "<td><a href=\"{}\"{}>{}</a></td>",
                    esc(&row_href(row)),
                    row.target,
                    label
                );
            } else {
                let _ = write!(output, "<td>{}</td>", rendered);
            }
        }
        output.push_str("</tr>");
    }
    output.push_str("</tbody></table></div>");
    let _ = base;
    output
}

fn render_base_cards(
    rows: &[BaseRow],
    fields: &[(String, Option<Expr>, String)],
    root: &Path,
    snapshot: &VaultSnapshot,
    formulas: &HashMap<String, Expr>,
    warnings: &mut Vec<String>,
) -> String {
    let mut output = String::from("<div class=\"base-cards\">");
    for row in rows {
        let _ = write!(
            output,
            "<div class=\"base-card\"><a href=\"{}\"{}>{}</a><div class=\"base-note\">{}</div>",
            esc(&row_href(row)),
            row.target,
            esc(&row.label),
            esc(&row.relative)
        );
        for (field, expression, label) in fields {
            if field == "file.name" || field == "file.path" {
                continue;
            }
            let value =
                eval_expression_for_row(expression, root, row, snapshot, formulas, warnings)
                    .and_then(Result::ok)
                    .unwrap_or(Val::Null);
            let rendered = render_cell_value(&value);
            if rendered.is_empty() {
                continue;
            }
            let _ = write!(
                output,
                "<div class=\"base-card-field\"><span>{}</span> {}</div>",
                esc(label),
                rendered
            );
        }
        output.push_str("</div>");
    }
    output.push_str("</div>");
    output
}

fn render_base_list(
    rows: &[BaseRow],
    fields: &[(String, Option<Expr>, String)],
    root: &Path,
    snapshot: &VaultSnapshot,
    formulas: &HashMap<String, Expr>,
    warnings: &mut Vec<String>,
) -> String {
    let mut output = String::from("<ul class=\"base-list\">");
    for row in rows {
        let _ = write!(
            output,
            "<li><a href=\"{}\"{}>{}</a>",
            esc(&row_href(row)),
            row.target,
            esc(&row.label)
        );
        let mut extras = Vec::new();
        for (field, expression, label) in fields {
            if field == "file.name" || field == "file.path" {
                continue;
            }
            let value =
                eval_expression_for_row(expression, root, row, snapshot, formulas, warnings)
                    .and_then(Result::ok)
                    .unwrap_or(Val::Null);
            let rendered = render_cell_value(&value);
            if !rendered.is_empty() {
                extras.push(format!(
                    "<span class=\"base-list-field\"><b>{}</b> {}</span>",
                    esc(label),
                    rendered
                ));
            }
        }
        if !extras.is_empty() {
            let _ = write!(output, " {}", extras.join(" "));
        }
        output.push_str("</li>");
    }
    output.push_str("</ul>");
    output
}

pub(crate) fn render_base(state: &AppState, path: &Path, requested_view: Option<usize>) -> String {
    const MAX_BASE_BYTES: usize = 512 * 1024;
    let root = &state.root;
    let snapshot = state.snapshot();
    let index = &snapshot.index;
    let title = stem_title(path);
    let mut warnings: Vec<String> = Vec::new();
    let mut source = match fs::read_to_string(path) {
        Ok(source) => source,
        Err(error) => {
            warnings.push(format!("Unable to read Base file: {error}"));
            String::new()
        }
    };
    if source.len() > MAX_BASE_BYTES {
        warnings.push("Base file is too large".into());
        source.clear();
    }
    let base: Yaml = if source.trim().is_empty() {
        Yaml::Null
    } else {
        match serde_yaml::from_str(&source) {
            Ok(value) => value,
            Err(error) => {
                warnings.push(format!("Invalid Base YAML: {error}"));
                Yaml::Null
            }
        }
    };
    let views: Vec<Yaml> = base
        .get("views")
        .and_then(Yaml::as_sequence)
        .cloned()
        .unwrap_or_default();
    let view_index = requested_view
        .filter(|index| *index < views.len())
        .unwrap_or(0);
    let view = views.get(view_index);
    let view_name = yaml_string(view, "name").unwrap_or("All files");
    let view_type = yaml_string(view, "type").unwrap_or("table");

    let mut formulas: HashMap<String, Expr> = HashMap::new();
    if let Some(mapping) = base.get("formulas").and_then(Yaml::as_mapping) {
        for (name, value) in mapping {
            let (Some(name), Some(source)) = (name.as_str(), value.as_str()) else {
                continue;
            };
            match parse_expression(source) {
                Ok(expression) => {
                    formulas.insert(name.to_ascii_lowercase(), expression);
                }
                Err(error) => {
                    warnings.push(format!("Invalid formula '{name}': {error}"));
                }
            }
        }
    }

    let order: Vec<String> = view
        .and_then(|view| view.get("order"))
        .and_then(Yaml::as_sequence)
        .map(|values| {
            values
                .iter()
                .filter_map(Yaml::as_str)
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .filter(|values| !values.is_empty())
        .unwrap_or_else(|| {
            vec![
                "file.name".into(),
                "file.path".into(),
                "file.ext".into(),
                "file.size".into(),
            ]
        });
    let fields: Vec<(String, Option<Expr>, String)> = order
        .iter()
        .map(|field| {
            (
                field.clone(),
                compile_field(field, &mut warnings),
                property_display_name(&base, field),
            )
        })
        .collect();

    let limit = view
        .and_then(|view| view.get("limit"))
        .and_then(Yaml::as_u64)
        .unwrap_or(200)
        .clamp(1, 500) as usize;
    let global_filter = base.get("filters");
    let view_filter = view.and_then(|view| view.get("filters"));
    let filters: Vec<FilterNode> = [global_filter, view_filter]
        .into_iter()
        .map(|value| compile_filter(value, &mut warnings))
        .collect();

    let mut sort_specs: Vec<(Option<Expr>, bool)> = Vec::new();
    if let Some(sort_value) = view.and_then(|view| view.get("sort")) {
        let items: Vec<&Yaml> = if let Some(sequence) = sort_value.as_sequence() {
            sequence.iter().collect()
        } else {
            vec![sort_value]
        };
        for item in items {
            let (property, descending) = if let Some(mapping) = item.as_mapping() {
                let property = yaml_get(mapping, "property")
                    .and_then(Yaml::as_str)
                    .unwrap_or("");
                let direction = yaml_get(mapping, "direction")
                    .and_then(Yaml::as_str)
                    .unwrap_or("ASC");
                (property, direction.eq_ignore_ascii_case("DESC"))
            } else if let Some(property) = item.as_str() {
                (property, false)
            } else {
                continue;
            };
            if !property.is_empty() {
                let expression = compile_field(property, &mut warnings);
                sort_specs.push((expression, descending));
            }
        }
    }
    let group_spec = view.and_then(|view| view.get("groupBy")).and_then(|value| {
        if let Some(property) = value.as_str().filter(|property| !property.is_empty()) {
            return Some((compile_field(property, &mut warnings), false));
        }
        let mapping = value.as_mapping()?;
        let property = yaml_get(mapping, "property")
            .and_then(Yaml::as_str)
            .filter(|value| !value.is_empty())?;
        let descending = yaml_get(mapping, "direction")
            .and_then(Yaml::as_str)
            .is_some_and(|value| value.eq_ignore_ascii_case("DESC"));
        Some((compile_field(property, &mut warnings), descending))
    });

    let simple =
        filters.iter().all(FilterNode::is_true) && sort_specs.is_empty() && group_spec.is_none();
    let mut rows: Vec<BaseRow> = Vec::new();
    for (file_index, candidate) in index.files.iter().enumerate() {
        if candidate.as_path() == path {
            continue;
        }
        let stamp = snapshot
            .stamps
            .get(file_index)
            .copied()
            .unwrap_or(FileStamp {
                len: 0,
                modified: None,
            });
        let values = if let Some(Some(values)) = snapshot.frontmatter.get(file_index) {
            values.clone()
        } else if is_markdown(candidate) && !snapshot.ready {
            cached_frontmatter_data(
                candidate,
                &state.frontmatter_cache,
                stamp.len,
                stamp.modified,
            )
            .1
        } else {
            empty_mapping()
        };
        let tags = snapshot
            .file_tags
            .get(file_index)
            .cloned()
            .unwrap_or_else(|| Arc::new(Vec::new()));
        let relative = candidate
            .strip_prefix(root)
            .map(normalized_rel)
            .unwrap_or_default();
        let folder = candidate
            .parent()
            .and_then(|parent| parent.strip_prefix(root).ok())
            .map(normalized_rel)
            .unwrap_or_default();
        let label = candidate
            .file_stem()
            .or_else(|| candidate.file_name())
            .map(|value| value.to_string_lossy().to_string())
            .unwrap_or_default();
        let row = BaseRow {
            file_index,
            path: candidate.clone(),
            relative,
            folder,
            label,
            target: if is_pdf(candidate) {
                " target=\"_blank\" rel=\"noopener\""
            } else {
                ""
            },
            len: stamp.len,
            modified: stamp.modified,
            values,
            tags,
        };
        if filters
            .iter()
            .all(|filter| filter_matches(filter, root, &snapshot, &formulas, &row, &mut warnings))
        {
            rows.push(row);
            if simple && rows.len() >= limit {
                break;
            }
        }
    }
    if !simple {
        rows = sorted_rows(rows, &sort_specs, root, &snapshot, &formulas, &mut warnings);
        rows.truncate(limit);
    }

    let groups: Vec<(String, Vec<BaseRow>)> = if let Some((expression, descending)) = group_spec {
        let mut keyed: Vec<(Val, String, Vec<BaseRow>)> = Vec::new();
        for row in rows {
            let value = eval_expression_for_row(
                &expression,
                root,
                &row,
                &snapshot,
                &formulas,
                &mut warnings,
            )
            .and_then(Result::ok)
            .unwrap_or(Val::Null);
            let label = if format_val(&value).is_empty() {
                "No value".to_string()
            } else {
                format_val(&value)
            };
            if let Some((_, _, entries)) = keyed
                .iter_mut()
                .find(|(existing, _, _)| values_equal(existing, &value))
            {
                entries.push(row);
            } else {
                keyed.push((value, label, vec![row]));
            }
        }
        keyed.sort_by(|left, right| {
            let ordering = compare_values(&left.0, &right.0);
            if descending {
                ordering.reverse()
            } else {
                ordering
            }
        });
        keyed
            .into_iter()
            .map(|(_, label, entries)| (label, entries))
            .collect()
    } else if rows.is_empty() {
        Vec::new()
    } else {
        vec![(String::new(), rows)]
    };

    let mut body = String::new();
    if views.len() > 1 {
        let relative = path
            .strip_prefix(root)
            .map(normalized_rel)
            .unwrap_or_default();
        let encoded = url_path(&relative);
        body.push_str("<nav class=\"base-views\" aria-label=\"Base views\">");
        for (index, view) in views.iter().enumerate() {
            let name = yaml_string(Some(view), "name").unwrap_or("All files");
            let active = if index == view_index {
                " class=\"active\" aria-current=\"page\""
            } else {
                ""
            };
            let _ = write!(
                body,
                "<a{} href=\"/base/{}?view={}\">{}</a>",
                active,
                encoded,
                index,
                esc(name)
            );
        }
        body.push_str("</nav>");
    }
    let shown_count: usize = groups.iter().map(|(_, entries)| entries.len()).sum();
    let _ = write!(
        body,
        "<p class=\"base-note\">{} · Showing {} file{}</p>",
        esc(view_name),
        shown_count,
        if shown_count == 1 { "" } else { "s" }
    );
    let mut results = String::new();
    if groups.is_empty() {
        results.push_str("<p class=\"empty\">No files match this Base.</p>");
    } else {
        for (group, entries) in &groups {
            if !group.is_empty() {
                let _ = write!(
                    results,
                    "<h2 class=\"base-group-title\">{}</h2>",
                    esc(group)
                );
            }
            if view_type.eq_ignore_ascii_case("list") {
                results.push_str(&render_base_list(
                    entries,
                    &fields,
                    root,
                    &snapshot,
                    &formulas,
                    &mut warnings,
                ));
            } else if view_type.eq_ignore_ascii_case("cards")
                || view_type.eq_ignore_ascii_case("kanban")
            {
                results.push_str(&render_base_cards(
                    entries,
                    &fields,
                    root,
                    &snapshot,
                    &formulas,
                    &mut warnings,
                ));
            } else {
                results.push_str(&render_base_table(
                    entries,
                    &fields,
                    &base,
                    root,
                    &snapshot,
                    &formulas,
                    &mut warnings,
                ));
            }
        }
    }
    if !warnings.is_empty() {
        body.push_str("<div class=\"base-warning\" role=\"status\">");
        for warning in warnings.iter().take(8) {
            let _ = write!(body, "<p>{}</p>", esc(warning));
        }
        body.push_str("</div>");
    }
    body.push_str(&results);
    format!(
        "<div class=\"layout\"><main><h1 class=\"note-title\">{}</h1><section class=\"base-view\">{}</section></main>{}</div>",
        esc(&title),
        body,
        toc_aside("")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basis_compare_values_is_a_strict_total_order() {
        let values = vec![
            Val::Null,
            Val::Bool(false),
            Val::Bool(true),
            Val::Num(-1.0),
            Val::Num(0.0),
            Val::Num(2.0),
            Val::Num(10.0),
            Val::Num(f64::INFINITY),
            Val::Num(f64::NAN),
            Val::Str(String::new()),
            Val::Str("2".into()),
            Val::Str("10".into()),
            Val::Str("a".into()),
            Val::Str("A".into()),
            Val::List(vec![]),
            Val::List(vec![Val::Num(1.0)]),
            Val::Map(BTreeMap::new()),
            Val::Root(Root::File),
            Val::Root(Root::Note),
        ];
        for value in &values {
            assert_eq!(compare_values(value, value), std::cmp::Ordering::Equal);
        }
        for left in &values {
            for right in &values {
                assert_eq!(
                    compare_values(left, right),
                    compare_values(right, left).reverse(),
                    "antisymmetry failed for {left:?} vs {right:?}"
                );
            }
        }
        for left in &values {
            for mid in &values {
                for right in &values {
                    let first = compare_values(left, mid);
                    let second = compare_values(mid, right);
                    let direct = compare_values(left, right);
                    if first == std::cmp::Ordering::Less && second == std::cmp::Ordering::Less {
                        assert_eq!(
                            direct,
                            std::cmp::Ordering::Less,
                            "transitivity failed: {left:?} < {mid:?} < {right:?}"
                        );
                    }
                    if first == std::cmp::Ordering::Equal && second == std::cmp::Ordering::Equal {
                        assert_eq!(direct, std::cmp::Ordering::Equal);
                    }
                }
            }
        }
        let mut sorted = values.clone();
        sorted.sort_by(compare_values);
        for pair in sorted.windows(2) {
            assert!(compare_values(&pair[0], &pair[1]) != std::cmp::Ordering::Greater);
        }
    }
}
