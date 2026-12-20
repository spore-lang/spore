use super::*;
use std::fmt::Write as _;
use std::sync::LazyLock;

const MESSAGES: &str = include_str!("zh-Hans.json");
static CHINESE: LazyLock<BTreeMap<&str, &str>> =
    LazyLock::new(|| serde_json::from_str(MESSAGES).unwrap());

impl Reading {
    fn label(&self, text: &'static str) -> &'static str {
        if self.ui == "zh-Hans" {
            CHINESE[text]
        } else {
            text
        }
    }
    fn notice(&self, key: &str) -> Option<String> {
        let choice = &self.choices[key];
        let prefix = match choice.selection {
            "fallback" => "Using original",
            "next_preference" => "Next preference",
            _ => return None,
        };
        Some(format!(
            "{} · {}",
            self.label(prefix),
            choice.resolved_language
        ))
    }
    fn labels(&self, entry: &Entry) -> String {
        let mut labels = vec![entry.kind];
        labels.extend(entry.origin);
        labels.extend(self.group(entry));
        let mut result = labels.join(" · ");
        if let Some(since) = &entry.since {
            write!(result, " · since {since}").unwrap();
        }
        result
    }
    fn outcome(&self, example: &Example) -> String {
        if let Some(value) = &example.value {
            format!(
                "{}  {value}  ·  {} {}",
                self.label("Expected value"),
                self.label("Type"),
                example.ty.as_deref().unwrap_or("None")
            )
        } else if let Some(ty) = &example.ty {
            format!("{}  {ty}", self.label("Expected type"))
        } else if example.stop == "static/reject" {
            self.label("Expected static rejection").into()
        } else {
            self.label("Expected static acceptance").into()
        }
    }
    fn status(&self, example: &Example) -> String {
        if example.verified_by.is_empty() {
            self.label("Syntax checked · No matching implementation observation")
                .into()
        } else {
            format!(
                "{} {} · {}",
                example.stop,
                self.label("Verified"),
                example.verified_by.join(", ")
            )
        }
    }
    fn summary<'a>(&'a self, key: &str, entry: &'a Entry) -> &'a str {
        self.text(key, entry).split('\n').next().unwrap()
    }
}

fn signature(entry: &Entry) -> String {
    let mut lines = entry.signature.lines();
    let mut result = lines.next().unwrap_or_default().to_owned();
    let indent = lines
        .clone()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start_matches([' ', '\t']).len())
        .min()
        .unwrap_or_default();
    for line in lines {
        result.push('\n');
        result.push_str(line.get(indent..).unwrap_or_default());
    }
    result
}

pub fn text(r: &Reference, view: &Reading, selected: Option<&str>) -> String {
    let mut lines = vec![];
    let mut parent = "";
    if let Some(key) = selected {
        let e = &r.entries[key];
        parent = &e.name;
        lines.extend(view.notice(key));
        lines.push(format!("{}  ·  {}", e.name, view.labels(e)));
        lines.push(format!("{}:{}", e.file, e.line));
        if let Some(note) = view.deprecated(key, e) {
            lines.push(format!("{} · {note}", view.label("Deprecated")));
        }
        if !e.signature.is_empty() {
            lines.extend([String::new(), signature(e)]);
        }
        lines.extend([String::new(), view.text(key, e).into()]);
        for id in &e.examples {
            let ex = &r.examples[id];
            lines.extend([
                String::new(),
                format!("{id}  ·  {}", view.status(ex)),
                if ex.snippet.is_empty() {
                    ex.source.trim_end().into()
                } else {
                    ex.snippet.clone()
                },
                view.outcome(ex),
                ex.file.clone(),
            ]);
        }
        lines.push(String::new());
    }
    for (key, entry) in r.members(parent) {
        let notice = view
            .notice(key)
            .map(|s| format!("  [{s}]"))
            .unwrap_or_default();
        lines.push(format!("{key}  {}{notice}", view.summary(key, entry)));
    }
    lines.join("\n").trim_end().into()
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}

pub(super) fn link(name: &str, label: &str) -> String {
    format!("<a href=\"#{}\">{}</a>", escape(name), escape(label))
}

fn example_html(view: &Reading, id: &str, ex: &Example) -> String {
    let opened = if ex.snippet.is_empty() && ex.source.lines().count() < 12 {
        " open"
    } else {
        ""
    };
    let snippet = if ex.snippet.is_empty() {
        String::new()
    } else {
        format!("<pre>{}</pre>", escape(&ex.snippet))
    };
    format!(
        r#"<section class="example">
    <div class="key">{}</div>
    {snippet}
    <div class="outcome">{}</div>
    <small>{}</small>
    <details{opened}><summary>{} · {}</summary>
    <button type="button" class="copy">{}</button>
    <pre>{}</pre><small>{}</small>
    </details></section>"#,
        escape(id),
        escape(&view.outcome(ex)),
        escape(&view.status(ex)),
        view.label("Full case"),
        escape(&ex.file),
        view.label("Copy program"),
        escape(ex.source.trim_end()),
        escape(&ex.rules.join(" · "))
    )
}

fn article(r: &Reference, view: &Reading, key: &str, e: &Entry) -> String {
    let parents: Vec<_> = e
        .name
        .match_indices('.')
        .map(|(i, _)| link(&e.name[..i], &e.name[..i]))
        .collect();
    let parent = if parents.is_empty() {
        view.label("Standard library").to_owned()
    } else {
        parents.join(" / ")
    };
    let mut parts = vec![
        format!(
            r#"<article id="{}" data-group="{}">"#,
            escape(key),
            escape(view.group(e).unwrap_or_default())
        ),
        format!(
            r#"<div class="crumb">{parent} <span>{}</span></div>"#,
            escape(&view.labels(e))
        ),
        format!("<h1>{} </h1>", link(key, &e.name)),
        format!("<small>{} · L{}</small>", escape(&e.file), e.line),
    ];
    if let Some(notice) = view.notice(key) {
        parts.push(format!(r#"<p class="warning">{}</p>"#, escape(&notice)));
    }
    if let Some(note) = view.deprecated(key, e) {
        parts.push(format!(
            r#"<p class="warning">{} · {}</p>"#,
            view.label("Deprecated"),
            escape(note)
        ));
    }
    if !e.signature.is_empty() {
        parts.push(format!(
            r#"<pre class="signature">{}</pre>"#,
            escape(&signature(e))
        ));
    }
    parts.push(format!(
        r#"<div class="doc" lang="{}" dir="auto">{}</div>"#,
        escape(&view.choices[key].resolved_language),
        markdown::render(view.text(key, e), Some((r, e)))
    ));
    if e.container() {
        let mut group = None;
        for (i, (child, m)) in r.members(&e.name).into_iter().enumerate() {
            if i == 0 {
                parts.push(format!("<h2>{}</h2>", view.label("Public members")));
            }
            if let Some(title) = view.group(m)
                && Some(title) != group
            {
                group = Some(title);
                parts.push(format!("<h3>{}</h3>", escape(title)));
            }
            let summary = markdown::render(view.summary(child, m), None);
            let summary = summary.trim_end();
            let summary = summary
                .strip_prefix("<p>")
                .and_then(|s| s.strip_suffix("</p>"))
                .unwrap_or(summary);
            parts.push(format!(
                r#"<div class="row">{}<span dir="auto">{summary}<small> {}</small></span></div>"#,
                link(child, &m.name[e.name.len() + 1..]),
                escape(&view.notice(child).unwrap_or_default())
            ));
        }
    }
    if !e.examples.is_empty() {
        parts.push(format!("<h2>{}</h2>", view.label("Conformance examples")));
        for id in &e.examples {
            parts.push(example_html(view, id, &r.examples[id]));
        }
    }
    parts.push("</article>".to_owned());
    parts.join("\n")
}

fn navigation(r: &Reference, parent: &str, nav: &mut Vec<String>) {
    for (key, e) in r.members(parent) {
        if parent.is_empty() {
            nav.push(format!("<strong>{}</strong>", link(key, key)));
        } else {
            nav.push(link(key, &e.name[e.module.len() + 1..]));
        }
        if e.container() {
            navigation(r, &e.name, nav);
        }
    }
}

pub fn html(
    library: &Library,
    view: &Reading,
    selected: Option<&str>,
    ui: Option<&str>,
) -> Result<String> {
    let r = library.reference;
    let mut nav = Vec::new();
    navigation(r, "", &mut nav);
    let modules: String = r
        .members("")
        .iter()
        .map(|(key, _)| link(key, key))
        .collect();
    let mut options = String::new();
    let mut articles = String::new();
    let mut templates = String::new();
    let source = &r.source_language;
    let mut editions = Vec::new();
    for tag in std::iter::once(source).chain(&r.translations) {
        if view.requested != std::slice::from_ref(tag)
            && !(view.requested.is_empty() && tag == source)
        {
            editions.push(library.read(std::slice::from_ref(tag), ui)?);
        }
    }
    for (i, edition) in std::iter::once(view).chain(&editions).enumerate() {
        let language = if edition.requested.is_empty() {
            source.clone()
        } else {
            edition.requested.join(" → ")
        };
        let mut title = match language.as_str() {
            "en" => "English".to_owned(),
            "zh-Hans" => "简体中文".to_owned(),
            _ => escape(&language),
        };
        let mut marker = String::new();
        if language == *source {
            marker = format!(r#" data-source="{title}""#);
            write!(title, " · {}", view.label("Original"))?;
        }
        write!(
            options,
            r#"<option value="{i}" data-ui="{}"{marker}>{title}</option>"#,
            edition.ui
        )?;
        let content = r
            .entries
            .iter()
            .map(|(key, entry)| article(r, edition, key, entry))
            .collect::<Vec<_>>()
            .join("\n");
        if i == 0 {
            articles = content;
        } else {
            write!(templates, "<template>{content}</template>")?;
        }
    }
    let home = r.members("")[0].0;
    let fields = BTreeMap::from([
        ("ui", view.ui.as_str()),
        ("library", view.label("Standard library")),
        ("menu", view.label("Menu")),
        ("search", view.label("Search library")),
        ("language", view.label("Language")),
        ("toc", view.label("Modules and public declarations")),
        ("messages", MESSAGES.trim()),
        ("articles", &articles),
        ("templates", &templates),
        ("options", &options),
        ("modules", &modules),
    ]);
    // Substitute only template tokens, never placeholders inside user prose or programs.
    let mut chunks = include_str!("reference.html").split('$');
    let mut page = chunks.next().unwrap().to_owned();
    for chunk in chunks {
        let (key, rest) = chunk.split_at(
            chunk
                .find(|c: char| !c.is_ascii_alphabetic())
                .unwrap_or(chunk.len()),
        );
        match key {
            "home" => page.push_str(&escape(home)),
            "initial" => page.push_str(&escape(selected.unwrap_or(home))),
            "count" => write!(page, "{}", r.entries.len())?,
            "nav" => page.push_str(&nav.join("\n")),
            _ => page.push_str(fields[key]),
        }
        page.push_str(rest);
    }
    Ok(page)
}
