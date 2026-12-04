use roxmltree::{Document, Node, ParsingOptions};
use serde::Serialize;
use std::io::{self, Cursor, Read};
use zip::ZipArchive;

const WORD: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const STRICT_WORD: &str = "http://purl.oclc.org/ooxml/wordprocessingml/main";
const RELS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const DOCUMENT_TYPES: [&str; 2] = [
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument",
    "http://purl.oclc.org/ooxml/officeDocument/relationships/officeDocument",
];

/// 表示 DOCX 正文中的段落或表格。
/// 表格的单元格还能包含段落和嵌套表格。
#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Block<'a> {
    Paragraph {
        text: String,
        style: Option<&'a str>,
    },
    Table {
        rows: Vec<Vec<Vec<Block<'a>>>>,
    },
}

/// 读取 DOCX 压缩包中的主文档 XML。
/// 按文档中的顺序输出段落和表格，不请求外部关系。
pub(super) fn parse(input: &[u8]) -> io::Result<Vec<u8>> {
    let mut archive = super::archive::open(input)?;
    let rels = read_xml(&mut archive, "_rels/.rels")?;
    let rels = xml(&rels)?;
    let root = rels.root_element();
    if !root.has_tag_name((RELS, "Relationships")) {
        return Err(invalid());
    }
    let mut main = root.children().filter(|node| {
        node.has_tag_name((RELS, "Relationship"))
            && node
                .attribute("Type")
                .is_some_and(|kind| DOCUMENT_TYPES.contains(&kind))
    });
    let relationship = main.next().ok_or_else(invalid)?;
    if main.next().is_some()
        || !matches!(
            relationship.attribute("TargetMode"),
            None | Some("Internal")
        )
    {
        return Err(invalid());
    }
    let target = relationship.attribute("Target").ok_or_else(invalid)?;
    let target = target.strip_prefix('/').unwrap_or(target);
    if target
        .split('/')
        .any(|part| part.is_empty() || part == "." || part == "..")
        || target.contains([':', '\\', '?', '#', '%'])
    {
        return Err(invalid());
    }
    let source = read_xml(&mut archive, target)?;
    let document = xml(&source)?;
    let root = document.root_element();
    if !is_word(root, "document") {
        return Err(invalid());
    }
    let body = root
        .children()
        .find(|node| is_word(*node, "body"))
        .ok_or_else(invalid)?;
    #[derive(Serialize)]
    struct Content<'a> {
        blocks: Vec<Block<'a>>,
    }
    serde_json::to_vec(&Content {
        blocks: blocks(body, 0)?,
    })
    .map_err(io::Error::other)
}

fn read_xml(archive: &mut ZipArchive<Cursor<&[u8]>>, name: &str) -> io::Result<String> {
    let mut xml = String::new();
    archive
        .by_name(name)
        .map_err(io::Error::other)?
        .read_to_string(&mut xml)?;
    Ok(xml)
}

fn xml(input: &str) -> io::Result<Document<'_>> {
    Document::parse_with_options(
        input,
        ParsingOptions {
            nodes_limit: 250_000,
            ..Default::default()
        },
    )
    .map_err(io::Error::other)
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid DOCX main document")
}

fn is_word(node: Node<'_, '_>, name: &str) -> bool {
    node.has_tag_name((WORD, name)) || node.has_tag_name((STRICT_WORD, name))
}

/// 按顺序读取一个容器内的段落和表格。
/// 限制嵌套深度，避免递归处理消耗过多资源。
fn blocks<'a>(parent: Node<'a, '_>, depth: usize) -> io::Result<Vec<Block<'a>>> {
    if depth >= 32 {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    let mut result = Vec::new();
    for node in parent.children().filter(Node::is_element) {
        if is_word(node, "p") {
            let style = node
                .children()
                .find(|child| is_word(*child, "pPr"))
                .and_then(|props| props.children().find(|child| is_word(*child, "pStyle")))
                .and_then(|style| {
                    style
                        .attribute((WORD, "val"))
                        .or_else(|| style.attribute((STRICT_WORD, "val")))
                });
            let mut text = String::new();
            paragraph_text(node, &mut text, 0)?;
            result.push(Block::Paragraph { text, style });
        } else if is_word(node, "tbl") {
            let rows = node
                .children()
                .filter(|row| is_word(*row, "tr"))
                .map(|row| {
                    row.children()
                        .filter(|cell| is_word(*cell, "tc"))
                        .map(|cell| blocks(cell, depth + 1))
                        .collect::<io::Result<Vec<_>>>()
                })
                .collect::<io::Result<Vec<_>>>()?;
            result.push(Block::Table { rows });
        } else if is_word(node, "sdt") {
            if let Some(content) = node.children().find(|child| is_word(*child, "sdtContent")) {
                result.extend(blocks(content, depth + 1)?);
            }
        } else if is_word(node, "ins") || is_word(node, "customXml") {
            result.extend(blocks(node, depth + 1)?);
        }
    }
    Ok(result)
}

/// 收集段落中可见的文字、空白和换行。
/// 域指令和绘图不进入提取结果。
fn paragraph_text(node: Node<'_, '_>, output: &mut String, depth: usize) -> io::Result<()> {
    if depth >= 32 {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    for child in node.children().filter(Node::is_element) {
        if is_word(child, "t") {
            output.push_str(child.text().unwrap_or_default());
        } else if is_word(child, "tab") {
            output.push('\t');
        } else if is_word(child, "br") || is_word(child, "cr") {
            output.push('\n');
        } else if [
            "r",
            "hyperlink",
            "ins",
            "fldSimple",
            "sdt",
            "sdtContent",
            "smartTag",
            "customXml",
        ]
        .iter()
        .any(|name| is_word(child, name))
        {
            paragraph_text(child, output, depth + 1)?;
        }
    }
    Ok(())
}
