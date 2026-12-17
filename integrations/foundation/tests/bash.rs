//! 验证 Bash、虚拟文件系统、LibreOffice 和 PDFium 的完整链路。
#![cfg(target_os = "linux")]

mod support;

#[path = "bash/limits.rs"]
mod limits;
#[path = "bash/ocr.rs"]
mod ocr;
#[path = "bash/structured.rs"]
mod structured;

use bash::{BashSession, SessionOptions};
use foundation::{AccessContext, PermissionsOptions};
use liteparse_foundation::LiteParsePlugin;
use opentelemetry::Context;
use std::{io, path::PathBuf, process::Command};
use test_support::S3;
use vfs::opendal::{Operator, services::Fs};

const MARKER: &str = "Foundation document marker";

/// 用 LibreOffice 生成测试文档。
/// 将真实 Office 文件交给 Bash，验证转换和解析。
fn fixture(
    dir: &tempfile::TempDir,
    source: &str,
    content: &str,
    format: &str,
    filter: &str,
) -> io::Result<Vec<u8>> {
    let path = dir.path().join(source);
    std::fs::write(&path, content)?;
    let profile = format!(
        "-env:UserInstallation=file://{}/profile",
        dir.path().display()
    );
    let mut cmd = Command::new("/usr/bin/soffice");
    if source.ends_with(".fodp") {
        cmd.arg("--infilter=OpenDocument Presentation Flat XML");
    }
    let result = cmd
        .arg(profile)
        .args(["--headless", "--convert-to", filter, "--outdir"])
        .arg(dir.path())
        .arg(&path)
        .output()?;
    assert!(result.status.success(), "{:?}", result);
    std::fs::read(path.with_extension(format))
}

#[tokio::test]
async fn parses_local_pdf_and_s3_office() -> Result<(), Box<dyn std::error::Error>> {
    let binaries = PathBuf::from(std::env::var_os("LITEPARSE_TEST_BIN").ok_or_else(|| {
        io::Error::other("LITEPARSE_TEST_BIN must point to the built LiteParse worker directory")
    })?)
    .canonicalize()?;
    let converter = binaries.join("lit-convert");
    let parser = binaries.join("lit-parse-worker");
    let pdfium = binaries.join("deps/libpdfium.so");
    let local_root = tempfile::tempdir()?;
    let local = Operator::new(Fs::default().root(local_root.path().to_str().unwrap()))?;
    let sample = include_bytes!("fixtures/sample.pdf").as_slice();
    local.write("sample.pdf", sample).await?;
    // 用稀疏文件验证输入上限，避免分配超限文件的数据。
    std::fs::File::create_new(local_root.path().join("oversized.pdf"))?
        .set_len(16 * 1024 * 1024 + 1)?;
    local
        .write("broken.pdf", b"%PDF-1.7\ninvalid document".as_slice())
        .await?;
    local
        .write(
            "receipt.png",
            include_bytes!("fixtures/receipt.png").as_slice(),
        )
        .await?;
    local
        .write(
            "receipt_scan.pdf",
            include_bytes!("fixtures/receipt_scan.pdf").as_slice(),
        )
        .await?;
    let s3 = S3::start()?;
    let store = s3.bucket("liteparse-test").await?.operator()?;
    store.write("project/sample.pdf", sample).await?;
    let model_dir = std::env::var_os("LITEPARSE_TEST_TESSDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/usr/share/tesseract-ocr/5/tessdata"));
    let scan = include_bytes!("fixtures/chinese-scan.pdf").as_slice();
    local.write("chinese-scan.pdf", scan).await?;
    store.write("project/chinese-scan.pdf", scan).await?;
    for name in ["chi_sim.traineddata", "eng.traineddata"] {
        let bytes = std::fs::read(model_dir.join(name))?;
        local
            .write(&format!("models/{name}"), bytes.clone())
            .await?;
        store
            .write(&format!("project/models/{name}"), bytes)
            .await?;
    }
    let source = tempfile::tempdir()?;
    let docx = fixture(
        &source,
        "report.fodt",
        include_str!("fixtures/report.fodt"),
        "docx",
        "docx:Office Open XML Text",
    )?;
    limits::check(&converter, &docx)?;
    let xlsx = fixture(
        &source,
        "sheet.fods",
        include_str!("fixtures/sheet.fods"),
        "xlsx",
        "xlsx:Calc MS Excel 2007 XML",
    )?;
    let slides = include_str!("fixtures/slide.fodp").replace("MARKER", MARKER);
    let pptx = fixture(
        &source,
        "slides.fodp",
        &slides,
        "pptx",
        "pptx:Impress MS PowerPoint 2007 XML",
    )?;
    store.write("project/slides.pptx", pptx).await?;
    store.write("project/report.docx", docx.clone()).await?;
    store.write("project/secret.docx", docx).await?;
    store
        .write("project/broken.docx", b"invalid ZIP".as_slice())
        .await?;
    store.write("project/sheet.xlsx", xlsx).await?;
    for (file, source_name, content, ext, filter) in [
        ("report.doc", "report.txt", MARKER, "doc", "doc:MS Word 97"),
        ("sheet.xls", "sheet.csv", MARKER, "xls", "xls:MS Excel 97"),
        (
            "slides.ppt",
            "slides.fodp",
            slides.as_str(),
            "ppt",
            "ppt:MS PowerPoint 97",
        ),
    ] {
        let bytes = fixture(&source, source_name, content, ext, filter)?;
        store.write(&format!("project/{file}"), bytes).await?;
    }
    let work = support::mount("/work", "office", "project");
    let pdf = support::mount("/work/local", "pdf", "");
    let service = support::foundation(
        [(
            "test",
            AccessContext {
                revision: "current".into(),
                mounts: vec![work.clone(), pdf.clone()],
                permissions: PermissionsOptions {
                    allow_read: Some(vec!["/work".into()]),
                    deny_read: Some(vec![
                        "/work/secret.docx".into(),
                        "/work/local/models/eng.traineddata".into(),
                    ]),
                    allow_write: Some(vec!["/work/result.json".into(), "/work/page.png".into()]),
                    ..Default::default()
                },
            },
        )]
        .into(),
        [(work.source, store.clone()), (pdf.source, local)].into(),
    );
    let plugin = LiteParsePlugin::new(converter, parser, pdfium)?;
    let request = support::request(&service, "test", Context::new()).await;
    let mut shell = BashSession::for_request_with(
        &request,
        SessionOptions {
            cwd: "/work".into(),
            plugins: vec![Box::new(plugin)],
            ..Default::default()
        },
        |builder| builder,
    )
    .await?;

    ocr::check(&mut shell).await?;

    let oversized = shell.exec("lit parse /work/local/oversized.pdf").await?;
    assert_ne!(oversized.exit_code, 0);
    assert!(oversized.stdout.is_empty());
    let error = String::from_utf8_lossy(&oversized.stderr);
    assert!(error.contains("file too large"), "{error}");
    let broken = shell.exec("lit parse /work/local/broken.pdf").await?;
    assert_ne!(broken.exit_code, 0);
    assert!(broken.stdout.is_empty());
    let mut local_pdf = None;
    for path in [
        "/work/local/sample.pdf",
        "sample.pdf",
        "/work/local/receipt.png",
        "/work/local/receipt_scan.pdf",
    ] {
        let result = shell.exec(&format!("lit parse {path} | cat")).await?;
        assert_eq!(
            result.exit_code,
            0,
            "{path}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        let json: serde_json::Value = serde_json::from_slice(&result.stdout)?;
        assert!(
            json["pages"]
                .as_array()
                .is_some_and(|pages| !pages.is_empty()),
            "{path}"
        );
        match path {
            "/work/local/sample.pdf" => local_pdf = Some(json),
            "sample.pdf" => assert_eq!(Some(json), local_pdf),
            _ => assert!(
                !json.to_string().contains("Article Count Amount Tax"),
                "{path}: {json}"
            ),
        }
    }

    let word = shell
        .exec("lit parse report.docx --output result.json")
        .await?;
    assert_eq!(
        word.exit_code,
        0,
        "{}",
        String::from_utf8_lossy(&word.stderr)
    );
    assert!(word.stdout.is_empty());
    let json = store.read("project/result.json").await?.to_vec();
    assert!(
        serde_json::from_slice::<serde_json::Value>(&json)?
            .to_string()
            .contains(MARKER)
    );
    for path in [
        "sheet.xlsx",
        "slides.pptx",
        "report.doc",
        "sheet.xls",
        "slides.ppt",
    ] {
        let result = shell.exec(&format!("lit parse {path} | cat")).await?;
        assert_eq!(
            result.exit_code,
            0,
            "{path}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(
            serde_json::from_slice::<serde_json::Value>(&result.stdout)?
                .to_string()
                .contains(MARKER),
            "{path}"
        );
    }

    structured::check(&mut shell, &store).await?;

    let screenshot = shell
        .exec("lit parse report.docx --page 1 --output page.png")
        .await?;
    assert_eq!(
        screenshot.exit_code,
        0,
        "{}",
        String::from_utf8_lossy(&screenshot.stderr)
    );
    assert!(screenshot.stdout.is_empty());
    let png = store.read("project/page.png").await?.to_vec();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(&png[12..16], b"IHDR");
    let absent = shell
        .exec("lit parse report.docx --page 999999 --output page.png")
        .await?;
    assert_ne!(absent.exit_code, 0);
    assert_eq!(store.read("project/page.png").await?.to_vec(), png);

    for (command, permission) in [
        ("lit parse secret.docx", "--allow-read"),
        ("lit parse secret.docx --structured", "--allow-read"),
        (
            "lit parse report.docx --output denied.json",
            "--allow-write",
        ),
        (
            "lit parse report.docx --page 1 --output denied.png",
            "--allow-write",
        ),
    ] {
        let denied = shell.exec(command).await?;
        assert_ne!(denied.exit_code, 0, "{command}");
        assert!(denied.stdout.is_empty());
        let error = String::from_utf8_lossy(&denied.stderr);
        assert!(error.contains(permission), "{command}: {error}");
    }
    assert!(!store.exists("project/denied.json").await?);
    assert!(!store.exists("project/denied.png").await?);
    Ok(())
}
