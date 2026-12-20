use super::*;
use pulldown_cmark::{CodeBlockKind, Event, Parser, Tag, TagEnd, html};

pub fn check_fences(item: &Entry) -> Result<()> {
    let mut events = Parser::new(&item.docstring).into_offset_iter();
    while let Some((event, range)) = events.next() {
        let Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))) = event else {
            continue;
        };
        if info.trim() != "spore" {
            continue;
        }
        let mut code = String::new();
        for (event, _) in events.by_ref() {
            match event {
                Event::Text(s) => code.push_str(&s),
                Event::End(TagEnd::CodeBlock) => break,
                _ => (),
            }
        }
        if code.trim().is_empty() {
            return Err(format!("{}: invalid spore fence: empty program", item.name).into());
        }
        if let Err(e) = sporec_parser::parse(&code) {
            let line = item.docstring[..range.start].matches('\n').count()
                + 1
                + code[..e.span.start].matches('\n').count();
            let offset = item.doc_offsets.get(line).copied().unwrap_or(item.start);
            return Err(format!("{}: invalid spore fence at byte {offset}: {e}", item.name).into());
        }
    }
    Ok(())
}

pub fn slots(text: &str) -> (String, IndexMap<String, String>) {
    let mut blocks = IndexMap::new();
    let mut template = String::new();
    let mut last = 0;
    for (event, range) in Parser::new(text).into_offset_iter() {
        if !matches!(event, Event::Start(Tag::CodeBlock(_))) {
            continue;
        }
        let start = text[..range.start].rfind('\n').map_or(0, |i| i + 1);
        let block = text[start..range.end].trim_end_matches('\n');
        let key = format!("{{{{code.{}}}}}", blocks.len() + 1);
        template.push_str(&text[last..start]);
        template.push_str(&key);
        blocks.insert(key, block.to_owned());
        last = start + block.len();
    }
    template.push_str(&text[last..]);
    (template, blocks)
}

fn control(text: &str) -> bool {
    text.chars().any(|c| (c.is_control() && !matches!(c, '\t'|'\n')) || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
}

fn safe_link(url: &str) -> bool {
    !control(url)
        && url.split_once(':').is_none_or(|(scheme, _)| {
            matches!(
                scheme.trim().to_ascii_lowercase().as_str(),
                "http" | "https" | "mailto"
            )
        })
}

fn protected(text: &str, translated: bool) -> Result<Vec<(&'static str, String)>> {
    let mut items = vec![];
    for (event, range) in Parser::new(text).into_offset_iter() {
        match event {
            Event::Code(code) => items.push(("code", code.into_string())),
            Event::Start(Tag::Link { dest_url, .. }) => {
                if translated && !safe_link(&dest_url) {
                    return Err("unsafe link".into());
                }
                items.push(("link", dest_url.into_string()));
            }
            Event::Start(Tag::CodeBlock(_)) => {
                items.push(("block", text[range].trim_end_matches('\n').into()))
            }
            Event::Html(_) | Event::InlineHtml(_) | Event::Start(Tag::Image { .. })
                if translated =>
            {
                return Err("HTML and images are forbidden".into());
            }
            Event::Text(s) if translated && control(&s) => {
                return Err("control characters are forbidden".into());
            }
            _ => (),
        }
    }
    items.sort();
    Ok(items)
}

pub fn translate(source: &str, value: &str) -> Result<String> {
    if control(value) {
        return Err("invalid text".into());
    }
    let (_, blocks) = slots(source);
    if value.matches("{{code.").count() != blocks.len()
        || value
            .split('\n')
            .filter(|s| s.contains("{{code."))
            .ne(blocks.keys().map(String::as_str))
    {
        return Err("missing, reordered or repeated code slots".into());
    }
    if Parser::new(value).any(|e| matches!(e, Event::Start(Tag::CodeBlock(_)))) {
        return Err("use code slots instead of literal code".into());
    }
    let text = value
        .split('\n')
        .map(|line| blocks.get(line).map_or(line, String::as_str))
        .collect::<Vec<_>>()
        .join("\n");
    if protected(source, false)? != protected(&text, true)? {
        return Err("changed code or link targets".into());
    }
    Ok(text)
}

pub fn render(text: &str, crosslink: Option<(&Reference, &Entry)>) -> String {
    let mut output = String::new();
    let mut link = None;
    let events = Parser::new(text).filter_map(|event| {
        Some(match event {
            Event::Html(text) | Event::InlineHtml(text) => Event::Text(text),
            Event::Start(Tag::Image { .. }) | Event::End(TagEnd::Image) => return None,
            Event::Start(Tag::Link {
                link_type,
                dest_url,
                title,
                id,
            }) => {
                link = Some(safe_link(&dest_url));
                if link == Some(false) {
                    return None;
                }
                Event::Start(Tag::Link {
                    link_type,
                    dest_url,
                    title,
                    id,
                })
            }
            Event::End(TagEnd::Link) => {
                if link.take() == Some(false) {
                    return None;
                }
                event
            }
            Event::Code(code) if link.is_none() => {
                let Some((reference, item)) = crosslink else {
                    return Some(Event::Code(code));
                };
                let local = format!("{}.{}", item.module, code);
                if let Some(name) = [code.as_ref(), &local]
                    .into_iter()
                    .find(|&name| name != item.name && reference.entries.contains_key(name))
                {
                    Event::Html(format!("<code>{}</code>", render::link(name, &code)).into())
                } else {
                    Event::Code(code)
                }
            }
            other => other,
        })
    });
    html::push_html(&mut output, events);
    output
}
