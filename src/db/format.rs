//! Reformatting SQL for the query console (the `sqlformat` crate).

use super::Kind;
use sqlformat::{Dialect, FormatOptions, Indent, QueryParams};

/// `text` laid out one clause per line, keywords in capitals. Strings and comments are kept as
/// written; `{{variables}}` are set aside while the text is laid out.
pub fn format_sql(kind: Kind, text: &str) -> String {
    let mut vars: Vec<String> = Vec::new();
    let hidden = regex::Regex::new(r"\{\{[^{}]*\}\}").expect("a fixed pattern").replace_all(text, |c: &regex::Captures| {
        vars.push(c[0].to_string());
        format!("__oskl_v{}__", vars.len() - 1)
    });
    let options = FormatOptions {
        indent: Indent::Spaces(2),
        uppercase: Some(true),
        dialect: match kind {
            Kind::Postgres => Dialect::PostgreSql,
            Kind::SqlServer => Dialect::SQLServer,
            _ => Dialect::Generic,
        },
        ..Default::default()
    };
    let mut out = sqlformat::format(&hidden, &QueryParams::None, &options);
    for (i, v) in vars.iter().enumerate() {
        out = out.replace(&format!("__oskl_v{i}__"), v);
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formatting_keeps_variables_strings_and_comments() {
        let text = "select a,b from t where name = '{{name}}  x''y' and id = {{ id }} and n > {{n}} -- keep {{me}}\n;select 1 /* c */ from u";
        let out = format_sql(Kind::Postgres, text);
        println!("{out}");
        for kept in ["'{{name}}  x''y'", "{{ id }}", "{{n}}", "-- keep {{me}}", "/* c */"] {
            assert!(out.contains(kept), "{kept} in\n{out}");
        }
        assert!(out.contains("SELECT\n  a,\n  b\nFROM\n  t\nWHERE"), "{out}");
        assert_eq!(out.matches("SELECT").count(), 2);
    }
}
