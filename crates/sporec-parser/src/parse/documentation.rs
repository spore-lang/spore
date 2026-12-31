//! Documentation is an opt-in projection. Neither comments nor their locations
//! participate in term equality, and normal compilation need not retain them.
use super::*;
use crate::lex::lines;

#[derive(Default)]
pub(super) struct Locations {
    pub(super) attributes: BTreeMap<usize, (Span, Span, usize)>,
    declarations: BTreeMap<usize, DeclarationRange>,
}

struct DeclarationRange {
    start: usize,
    signature: usize,
    contract: usize,
    end: usize,
}

#[derive(Default, Debug)]
pub struct Documentation<'s> {
    pub declarations: Vec<Declaration<'s>>,
    pub errors: Vec<ParseError>,
}

#[derive(Default, Debug)]
pub struct Declaration<'s> {
    pub name: String,
    pub kind: &'static str,
    pub span: Span,
    pub line: usize,
    pub signature: &'s str,
    pub origin: Option<&'static str>,
    pub tokens: Vec<&'s str>,
    pub definition: bool,
    pub text: String,
    pub offsets: Vec<usize>,
    pub since: Option<String>,
    pub deprecated: Option<String>,
    pub examples: Vec<String>,
}

fn located(source: &str) -> Result<(Parser<'_>, Module)> {
    let mut parser = parser(source, lex::scan(source, |_| {})?)?;
    parser.docs = Some(Locations::default());
    let tree = parser.module()?;
    Ok((parser, tree))
}

/// Examples can select private top-level bindings, never nested declarations.
pub fn bindings(source: &str) -> Result<Vec<Located<String>>> {
    let (parser, tree) = located(source)?;
    let ranges = parser.docs.unwrap().declarations;
    Ok(tree
        .items
        .into_iter()
        .filter(|d| matches!(d.kind, Kind::Fn | Kind::Static))
        .map(|d| {
            let range = &ranges[&d.name.span.start];
            Located {
                node: d.name.node,
                span: Span::new(
                    parser.tokens[range.start].start,
                    parser.tokens[range.end - 1].end,
                ),
            }
        })
        .collect())
}

/// Return a module or type member's body name and signature hints from its
/// scope. Token matches are not resolved dependencies.
pub fn definition_context(source: &str, offset: usize) -> Result<(Option<String>, Vec<&str>)> {
    let (p, tree) = located(source)?;
    let ranges = &p.docs.as_ref().unwrap().declarations;
    // A block-local declaration (including its signature) is not a hole in
    // the surrounding function's implementation.
    let Some((&key, _)) = ranges
        .range(..=offset)
        .rev()
        .find(|(_, range)| offset < p.tokens[range.end - 1].end)
    else {
        return Ok((None, vec![]));
    };
    let mut scopes = vec![tree.items.as_slice()];
    let (items, owner) = loop {
        let Some(items) = scopes.pop() else {
            return Ok((None, vec![]));
        };
        if let Some(owner) = items.iter().find(|item| item.name.span.start == key) {
            break (items, owner);
        }
        scopes.extend(
            items
                .iter()
                .filter(|d| !d.members.is_empty())
                .map(|d| d.members.as_slice()),
        );
    };
    let supported = |item: &Item| {
        matches!(
            item.kind,
            Kind::Fn | Kind::Static | Kind::Method | Kind::Property
        )
    };
    if !supported(owner)
        || !owner
            .body
            .as_ref()
            .is_some_and(|body| (body.span.start..body.span.end).contains(&offset))
    {
        return Ok((None, vec![]));
    }
    let mut signatures = vec![];
    for item in items.iter().filter(|item| supported(item)) {
        let range = &ranges[&item.name.span.start];
        let end = p.signature_end(item, range.contract, range.end);
        if (range.contract..end).any(|i| p.at(i) == owner.name.node) {
            signatures.push(&source[p.tokens[range.signature].start..p.tokens[end - 1].end]);
        }
    }
    Ok((Some(owner.name.node.clone()), signatures))
}

pub fn extract<'s>(module: &str, source: &'s str) -> Result<Documentation<'s>> {
    let (parser, tree) = located(source)?;
    let mut output = Documentation::default();
    let mut root = Declaration {
        name: module.to_owned(),
        kind: "module",
        span: Span::new(0, source.len()),
        line: 1,
        ..Declaration::default()
    };
    let mut prefix = lines(&source[..parser.tokens[0].start]);
    let empty = parser.at(0).is_empty();
    if !empty {
        prefix.pop();
    }
    let mut prefix = prefix
        .into_iter()
        .skip_while(|(_, s)| s.trim().is_empty())
        .peekable();
    let mut title = Vec::new();
    while let Some(line) = prefix.peek().and_then(|(_, s)| doc_line(s)) {
        title.push(line);
        prefix.next();
    }
    if prefix.next().map_or(empty, |(_, s)| s.trim().is_empty()) {
        root.text = title.join("\n");
    }
    if parser.at(0) == "@" && parser.at(1) == "doc" && parser.at(3) == "module" {
        parser.metadata(&mut root, 0, 1, &mut output.errors);
    }
    output.declarations.push(root);
    let starts: Vec<_> = lines(source)
        .into_iter()
        .map(|(offset, _)| offset)
        .collect();
    parser.visit(&tree.items, module, true, &mut output);
    for item in &mut output.declarations {
        item.line = starts.partition_point(|&pos| pos <= item.span.start);
    }
    Ok(output)
}

fn doc_line(line: &str) -> Option<&str> {
    let body = line.trim_start_matches([' ', '\t']).strip_prefix("##")?;
    if body.is_empty() {
        Some("")
    } else {
        body.strip_prefix([' ', '\t'])
    }
}

fn comment(gap: &str, at_start: bool) -> String {
    let mut lines = lines(gap);
    lines.pop();
    let mut body: Vec<_> = lines
        .into_iter()
        .skip(usize::from(!at_start))
        .rev()
        .map_while(|(_, s)| doc_line(s))
        .collect();
    body.reverse();
    body.join("\n")
}

impl<'s> Parser<'s> {
    pub(super) fn record(&mut self, item: &Item, start: usize, signature: usize, contract: usize) {
        if let Some(docs) = &mut self.docs {
            docs.declarations.insert(
                item.name.span.start,
                DeclarationRange {
                    start,
                    signature,
                    contract,
                    end: self.pos,
                },
            );
        }
    }

    fn metadata(
        &self,
        entry: &mut Declaration,
        mut index: usize,
        end: usize,
        errors: &mut Vec<ParseError>,
    ) {
        let docs = self.docs.as_ref().unwrap();
        while index < end {
            let (span, literal, next) = docs.attributes[&self.tokens[index].start];
            let name = &self.source[span.start..span.end];
            let raw = &self.source[literal.start..literal.end];
            let mut offsets = Vec::new();
            let value = if raw.starts_with("\"\"\"") {
                lex::block_string(raw, |offset| offsets.push(literal.start + offset))
            } else {
                let mut text = String::new();
                let mut chars = raw[1..raw.len() - 1].chars();
                while let Some(c) = chars.next() {
                    if c != '\\' {
                        text.push(c);
                    } else if let Some(escaped @ ('\\' | '"')) = chars.next() {
                        text.push(escaped);
                    } else {
                        errors.push(ParseError {
                            span: literal,
                            message: format!("invalid escape in {name}"),
                            help: None,
                        });
                    }
                }
                text
            };
            let duplicate = match name {
                "@doc.example" => entry.examples.contains(&value),
                "@since" => entry.since.is_some(),
                "@deprecated" => entry.deprecated.is_some(),
                _ => !entry.text.trim().is_empty(),
            };
            if value.trim().is_empty() || duplicate {
                let reason = if duplicate { "duplicate" } else { "empty" };
                errors.push(ParseError {
                    span,
                    message: format!("{reason} {name}"),
                    help: None,
                });
            } else {
                match name {
                    "@doc.example" => entry.examples.push(value),
                    "@since" => entry.since = Some(value),
                    "@deprecated" => entry.deprecated = Some(value),
                    _ => {
                        entry.text = value;
                        entry.offsets = offsets;
                    }
                }
            }
            index = next;
        }
    }

    fn visit(&self, items: &[Item], parent: &str, visible: bool, output: &mut Documentation<'s>) {
        for item in items {
            let Some(range) = self
                .docs
                .as_ref()
                .unwrap()
                .declarations
                .get(&item.name.span.start)
            else {
                continue;
            };
            let DeclarationRange {
                start,
                signature,
                contract,
                end,
            } = *range;
            let span = Span::new(self.tokens[start].start, self.tokens[end - 1].end);
            let previous = if start == 0 {
                0
            } else {
                self.tokens[start - 1].end
            };
            let mut entry = Declaration {
                span,
                text: comment(&self.source[previous..span.start], previous == 0),
                ..Declaration::default()
            };
            self.metadata(&mut entry, start, signature, &mut output.errors);
            if item.kind == Kind::Cases {
                if start != signature {
                    output.errors.push(ParseError {
                        span,
                        message: "attach attributes to individual cases".into(),
                        help: None,
                    });
                }
                self.visit(&item.members, parent, visible, output);
                continue;
            }
            if item.public.is_none() && item.kind != Kind::Case {
                continue;
            }
            let visible = visible && item.public.as_deref().is_none_or(str::is_empty);
            let head = self.signature_end(item, contract, end);
            let head_end = if head == end {
                span.end
            } else {
                self.tokens[head].start
            };
            entry.signature = self.source[self.tokens[signature].start..head_end].trim_end();
            let local = if item.name.node.is_empty() {
                entry.signature
            } else {
                &item.name.node
            };
            let name = format!("{parent}.{local}");
            if !visible {
                if entry.text.trim().is_empty() {
                    output.errors.push(ParseError {
                        span,
                        message: format!("missing docstring: {name}"),
                        help: None,
                    });
                }
            } else {
                entry.name = name.clone();
                entry.kind = match item.kind {
                    Kind::Module => "module",
                    Kind::Type => "type",
                    Kind::Case => "case",
                    Kind::Fn => "fn",
                    Kind::Method => "method",
                    Kind::Field => "field",
                    Kind::Property => "property",
                    Kind::Static => "static",
                    Kind::Overload => "overload",
                    Kind::Operator => "operator",
                    _ => "membership",
                };
                entry.origin = match item.source {
                    Source::Ordinary => None,
                    Source::Extern => Some("extern"),
                    Source::Axiom => Some("axiom"),
                    Source::Primitive => Some("primitive"),
                };
                entry.definition = item.body.is_some() || item.kind == Kind::Overload;
                let full = item.kind == Kind::Field
                    || (item.kind == Kind::Static && item.annotation.is_none());
                entry.tokens = self.contract_tokens(contract, if full { end } else { head });
                output.declarations.push(entry);
            }
            descend(|| self.visit(&item.members, &name, visible, output));
        }
    }

    fn signature_end(&self, item: &Item, start: usize, end: usize) -> usize {
        if item.kind == Kind::Overload {
            return end;
        }
        if matches!(item.kind, Kind::Static | Kind::Field | Kind::Property)
            && let Some(body) = &item.body
        {
            return (start..end)
                .rfind(|&i| self.tokens[i].end <= body.span.start && self.at(i) == "=")
                .unwrap();
        }
        let mut i = start;
        while i < end - 1 {
            if self.mate[i] == end - 1 {
                return i;
            }
            i = self.mate[i].max(i) + 1;
        }
        end - 1
    }

    fn contract_tokens(&self, mut i: usize, end: usize) -> Vec<&'s str> {
        let mut tokens = Vec::new();
        while i < end {
            let piece = self.at(i);
            // The grammar represents both delimiters of an explicit purity arrow as single tokens.
            if matches!((piece, self.at(i + 1)), ("-", "[") | ("]", "->"))
                && self.tokens[i].end == self.tokens[i + 1].start
            {
                tokens.push(&self.source[self.tokens[i].start..self.tokens[i + 1].end]);
                i += 2;
            } else {
                if piece != ";" {
                    tokens.push(piece);
                }
                i += 1;
            }
        }
        tokens
    }
}
