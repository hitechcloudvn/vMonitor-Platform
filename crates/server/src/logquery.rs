//! Ngôn ngữ tìm kiếm log: `level:error service:api "hết thời gian" status>=500 -path:/health (a OR b)`.
//! Cùng một cú pháp dùng cho tìm kiếm (biên dịch sang SQL) và bộ lọc pipeline (khớp trong bộ nhớ).

use crate::{ch::Params, pipeline::LogRecord};

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    All,
    And(Vec<Expr>),
    Or(Vec<Expr>),
    Not(Box<Expr>),
    Text(String),
    Field { name: String, op: Op, value: String },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Op {
    Eq,
    Gt,
    Ge,
    Lt,
    Le,
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Open,
    Close,
    Or,
    And,
    Not,
    Text(String),
    Field(String, Op, String),
}

const MAX_LEN: usize = 4096;
const MAX_DEPTH: usize = 32;

fn lex(s: &str) -> Result<Vec<Tok>, String> {
    let c: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut out = vec![];
    // Đọc chuỗi trong nháy kép, `i` đang ở dấu nháy mở.
    let quoted = |i: &mut usize| -> Result<String, String> {
        let mut v = String::new();
        *i += 1;
        while *i < c.len() {
            match c[*i] {
                '\\' if *i + 1 < c.len() => {
                    v.push(c[*i + 1]);
                    *i += 2;
                }
                '"' => {
                    *i += 1;
                    return Ok(v);
                }
                ch => {
                    v.push(ch);
                    *i += 1;
                }
            }
        }
        Err("Thiếu dấu nháy kép đóng".into())
    };
    while i < c.len() {
        match c[i] {
            ch if ch.is_whitespace() => i += 1,
            '(' => {
                out.push(Tok::Open);
                i += 1;
            }
            ')' => {
                out.push(Tok::Close);
                i += 1;
            }
            '-' if i + 1 < c.len() && !c[i + 1].is_whitespace() => {
                out.push(Tok::Not);
                i += 1;
            }
            '"' => out.push(Tok::Text(quoted(&mut i)?)),
            _ => {
                let start = i;
                let mut field = None;
                while i < c.len() && !c[i].is_whitespace() && !matches!(c[i], '(' | ')' | '"') {
                    if field.is_none() && i > start && matches!(c[i], ':' | '>' | '<') {
                        let name: String = c[start..i].iter().collect();
                        if name.chars().all(|x| x.is_alphanumeric() || "_.-@/".contains(x)) {
                            if c[i] == ':' {
                                i += 1;
                            }
                            let op = match (c.get(i), c.get(i + 1)) {
                                (Some('>'), Some('=')) => (Op::Ge, 2),
                                (Some('<'), Some('=')) => (Op::Le, 2),
                                (Some('>'), _) => (Op::Gt, 1),
                                (Some('<'), _) => (Op::Lt, 1),
                                _ => (Op::Eq, 0),
                            };
                            i += op.1;
                            field = Some((name, op.0));
                            break;
                        }
                    }
                    i += 1;
                }
                match field {
                    Some((name, op)) => {
                        let v = if c.get(i) == Some(&'"') {
                            quoted(&mut i)?
                        } else {
                            let s = i;
                            while i < c.len() && !c[i].is_whitespace() && c[i] != ')' {
                                i += 1;
                            }
                            c[s..i].iter().collect()
                        };
                        if v.is_empty() {
                            return Err(format!("Thiếu giá trị cho trường {name}"));
                        }
                        if op != Op::Eq && v.parse::<f64>().is_err() {
                            return Err(format!("So sánh {name} cần giá trị số"));
                        }
                        out.push(Tok::Field(name, op, v));
                    }
                    None => {
                        let w: String = c[start..i].iter().collect();
                        out.push(match w.as_str() {
                            "OR" => Tok::Or,
                            "AND" => Tok::And,
                            "NOT" => Tok::Not,
                            _ => Tok::Text(w),
                        });
                    }
                }
            }
        }
    }
    Ok(out)
}

pub fn parse(s: &str) -> Result<Expr, String> {
    if s.len() > MAX_LEN {
        return Err("Truy vấn quá dài".into());
    }
    let toks = lex(s)?;
    if toks.is_empty() || toks == [Tok::Text("*".into())] {
        return Ok(Expr::All);
    }
    let mut p = Parser { t: toks, i: 0 };
    let e = p.or(0)?;
    if p.i < p.t.len() {
        return Err("Dư dấu ngoặc đóng".into());
    }
    Ok(e)
}

struct Parser {
    t: Vec<Tok>,
    i: usize,
}

impl Parser {
    fn or(&mut self, d: usize) -> Result<Expr, String> {
        if d > MAX_DEPTH {
            return Err("Truy vấn lồng quá sâu".into());
        }
        let mut v = vec![self.and(d)?];
        while self.t.get(self.i) == Some(&Tok::Or) {
            self.i += 1;
            v.push(self.and(d)?);
        }
        Ok(if v.len() == 1 { v.pop().unwrap() } else { Expr::Or(v) })
    }

    fn and(&mut self, d: usize) -> Result<Expr, String> {
        let mut v = vec![];
        loop {
            match self.t.get(self.i) {
                Some(Tok::And) if !v.is_empty() => self.i += 1,
                None | Some(Tok::Or) | Some(Tok::Close) => break,
                _ => v.push(self.unary(d)?),
            }
        }
        match v.len() {
            0 => Err("Thiếu điều kiện tìm kiếm".into()),
            1 => Ok(v.pop().unwrap()),
            _ => Ok(Expr::And(v)),
        }
    }

    fn unary(&mut self, d: usize) -> Result<Expr, String> {
        if d > MAX_DEPTH {
            return Err("Truy vấn lồng quá sâu".into());
        }
        let t = self.t.get(self.i).cloned();
        self.i += 1;
        match t {
            Some(Tok::Not) => Ok(Expr::Not(Box::new(self.unary(d + 1)?))),
            Some(Tok::Open) => {
                let e = self.or(d + 1)?;
                if self.t.get(self.i) != Some(&Tok::Close) {
                    return Err("Thiếu dấu ngoặc đóng".into());
                }
                self.i += 1;
                Ok(e)
            }
            Some(Tok::Text(s)) => Ok(Expr::Text(s)),
            Some(Tok::Field(name, op, value)) => Ok(Expr::Field { name, op, value }),
            _ => Err("Cú pháp tìm kiếm không hợp lệ".into()),
        }
    }
}

/// Chuyển chuỗi có ký tự đại diện `*` thành mẫu LIKE, thoát các ký tự đặc biệt khác.
fn like(v: &str) -> String {
    let mut o = String::new();
    for c in v.chars() {
        match c {
            '*' => o.push('%'),
            '%' | '_' | '\\' => {
                o.push('\\');
                o.push(c);
            }
            _ => o.push(c),
        }
    }
    o
}

fn wildcard(pat: &str, s: &str) -> bool {
    let parts: Vec<&str> = pat.split('*').collect();
    if parts.len() == 1 {
        return pat == s;
    }
    let Some(mut rest) = s.strip_prefix(parts[0]) else { return false };
    for p in &parts[1..parts.len() - 1] {
        match rest.find(p) {
            Some(i) => rest = &rest[i + p.len()..],
            None => return false,
        }
    }
    rest.ends_with(parts[parts.len() - 1])
}

impl Expr {
    /// Biên dịch sang điều kiện WHERE; mọi giá trị đều là tham số bind.
    pub fn sql(&self, p: &mut Params) -> String {
        match self {
            Expr::All => "1".into(),
            Expr::And(v) => join(v, " AND ", p),
            Expr::Or(v) => join(v, " OR ", p),
            Expr::Not(e) => format!("NOT ({})", e.sql(p)),
            Expr::Text(t) => {
                let pat = format!("%{}%", like(&t.to_ascii_lowercase()));
                format!("lower(body) LIKE {}", p.string(&pat))
            }
            Expr::Field { name, op, value } => {
                let col = match name.as_str() {
                    "level" | "source" | "host" | "service" | "trace_id" | "span_id" => name.clone(),
                    "message" | "body" => "body".into(),
                    _ => format!("attrs[{}]", p.string(name)),
                };
                match op {
                    Op::Eq if value == "*" => format!("{col} != ''"),
                    Op::Eq if name == "level" => format!("{col} = {}", p.string(normalize_level(value).0)),
                    Op::Eq if value.contains('*') => format!("{col} LIKE {}", p.string(&like(value))),
                    Op::Eq => format!("{col} = {}", p.string(value)),
                    _ => {
                        let s = match op {
                            Op::Gt => ">",
                            Op::Ge => ">=",
                            Op::Lt => "<",
                            _ => "<=",
                        };
                        format!("ifNull(toFloat64OrNull(toString({col})) {s} {}, 0)", p.float(value.parse().unwrap_or(0.0)))
                    }
                }
            }
        }
    }

    pub fn matches(&self, r: &LogRecord) -> bool {
        match self {
            Expr::All => true,
            Expr::And(v) => v.iter().all(|e| e.matches(r)),
            Expr::Or(v) => v.iter().any(|e| e.matches(r)),
            Expr::Not(e) => !e.matches(r),
            Expr::Text(t) => {
                wildcard(&format!("*{}*", t.to_ascii_lowercase()), &r.body.to_ascii_lowercase())
            }
            Expr::Field { name, op, value } => {
                let got = r.get(name).unwrap_or_default();
                match op {
                    Op::Eq if value == "*" => !got.is_empty(),
                    Op::Eq if name == "level" => got == normalize_level(value).0,
                    Op::Eq => wildcard(value, got),
                    _ => match (got.trim().parse::<f64>(), value.parse::<f64>()) {
                        (Ok(a), Ok(b)) => match op {
                            Op::Gt => a > b,
                            Op::Ge => a >= b,
                            Op::Lt => a < b,
                            _ => a <= b,
                        },
                        _ => false,
                    },
                }
            }
        }
    }
}

fn join(v: &[Expr], sep: &str, p: &mut Params) -> String {
    format!("({})", v.iter().map(|e| e.sql(p)).collect::<Vec<_>>().join(sep))
}

/// Chuẩn hóa mức độ log của các framework và syslog về một bộ tên chung.
pub fn normalize_level(s: &str) -> (&'static str, u8) {
    match s.trim().to_ascii_lowercase().as_str() {
        "trace" | "verbose" | "finest" => ("trace", 1),
        "debug" | "fine" | "dbg" | "7" => ("debug", 2),
        "warn" | "warning" | "4" => ("warn", 4),
        "error" | "err" | "severe" | "3" => ("error", 5),
        "fatal" | "critical" | "crit" | "alert" | "emerg" | "emergency" | "panic" | "0" | "1" | "2" => ("fatal", 6),
        _ => ("info", 3),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec() -> LogRecord {
        let mut r = LogRecord { body: "Connection TIMEOUT to db-1".into(), level: "error".into(), service: "api".into(), ..Default::default() };
        r.attrs.insert("status".into(), "503".into());
        r.attrs.insert("path".into(), "/v1/orders".into());
        r
    }

    #[test]
    fn matching() {
        for (q, want) in [
            ("", true),
            ("timeout", true),
            ("level:ERROR service:api", true),
            ("level:critical", false),
            ("status>=500", true),
            ("status:>=500 status<504", true),
            ("status>503", false),
            ("-path:/health", true),
            ("path:/v1/*", true),
            ("path:/v2/*", false),
            ("(foo OR timeout) AND NOT service:web", true),
            ("\"to db-1\"", true),
            ("trace_id:*", false),
            ("missing>1", false),
            ("tim*db", true),
        ] {
            assert_eq!(parse(q).unwrap().matches(&rec()), want, "{q}");
        }
    }

    #[test]
    fn errors() {
        for q in ["(a", "a)", "\"abc", "status>abc", "level:", "a OR", "OR", &"(".repeat(100), &"-".repeat(500)] {
            assert!(parse(q).is_err(), "{q}");
        }
    }

    #[test]
    fn sql_never_inlines_values() {
        let mut p = Params::new();
        let s = parse(r#"x' foo:"a') OR 1=1 --" n>5 100%"#).unwrap().sql(&mut p);
        assert!(!s.contains("1=1") && !s.contains("foo") && !s.contains("x'"), "{s}");
        assert!(s.contains("{a0:String}"));
    }
}
