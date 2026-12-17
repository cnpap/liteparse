use bash::BashSession;
use vfs::opendal::Operator;

/// 从 Bash 读取 S3 中的 DOCX 和 XLSX。
/// 检查正文结构、单元格以及结果写回。
pub(super) async fn check(
    shell: &mut BashSession,
    store: &Operator,
) -> Result<(), Box<dyn std::error::Error>> {
    let word = shell
        .exec("lit parse report.docx --structured | cat")
        .await?;
    assert_eq!(
        word.exit_code,
        0,
        "{}",
        String::from_utf8_lossy(&word.stderr)
    );
    let data: serde_json::Value = serde_json::from_slice(&word.stdout)?;
    let blocks = data["blocks"].as_array().unwrap();
    assert_eq!(blocks.len(), 3);
    assert_eq!(blocks[0]["type"], "paragraph");
    assert_eq!(blocks[0]["text"], super::MARKER);
    assert_eq!(blocks[1]["type"], "table");
    assert_eq!(blocks[1]["rows"][0][0][0]["text"], "Item");
    assert_eq!(blocks[1]["rows"][0][1][0]["text"], "A & B");
    assert_eq!(blocks[1]["rows"][0][1][1]["text"], "Second paragraph");
    assert_eq!(blocks[2]["text"], "Tail");

    let saved = shell
        .exec("lit parse report.docx --structured --output result.json")
        .await?;
    assert_eq!(
        saved.exit_code,
        0,
        "{}",
        String::from_utf8_lossy(&saved.stderr)
    );
    assert!(saved.stdout.is_empty());
    assert_eq!(
        store.read("project/result.json").await?.to_vec(),
        word.stdout
    );
    let broken = shell
        .exec("lit parse broken.docx --structured --output result.json")
        .await?;
    assert_eq!(broken.exit_code, 1);
    assert!(broken.stdout.is_empty());
    assert_eq!(
        store.read("project/result.json").await?.to_vec(),
        word.stdout
    );

    let structured = shell
        .exec("lit parse sheet.xlsx --structured | cat")
        .await?;
    assert_eq!(
        structured.exit_code,
        0,
        "{}",
        String::from_utf8_lossy(&structured.stderr)
    );
    let data: serde_json::Value = serde_json::from_slice(&structured.stdout)?;
    let sheets = data["sheets"].as_array().unwrap();
    assert_eq!(sheets.len(), 2);
    assert_eq!(sheets[0]["name"], "Sales");
    assert_eq!(sheets[0]["cells"][0]["value"], super::MARKER);
    let formula = &sheets[0]["cells"][2];
    assert_eq!(formula["row"], 2);
    assert_eq!(formula["column"], 2);
    assert_eq!(formula["value"].as_f64(), Some(42.0));
    assert_eq!(formula["formula"], "A2*2");
    assert_eq!(sheets[1]["name"], "Notes");
    assert_eq!(sheets[1]["cells"][0]["value"], true);
    let saved = shell
        .exec("lit parse sheet.xlsx --structured --output result.json")
        .await?;
    assert_eq!(
        saved.exit_code,
        0,
        "{}",
        String::from_utf8_lossy(&saved.stderr)
    );
    assert_eq!(
        store.read("project/result.json").await?.to_vec(),
        structured.stdout
    );

    Ok(())
}
