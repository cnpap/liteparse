use bash::BashSession;

/// 从本地和 S3 工作区读取模型，识别只有图像的扫描件。
/// 同时验证模型缺失、禁止读取和非法语言参数。
pub(super) async fn check(shell: &mut BashSession) -> Result<(), Box<dyn std::error::Error>> {
    for (input, model_dir, language, expected) in [
        (
            "/work/local/chinese-scan.pdf",
            "/work/local/models",
            "chi_sim",
            "虚拟工作区模型",
        ),
        ("chinese-scan.pdf", "models", "chi_sim+eng", "FOUNDATION"),
    ] {
        let result = shell.exec(&format!(
            "lit parse {input} --ocr-backend tesseract --ocr-language {language} --tessdata-path {model_dir}"
        )).await?;
        assert_eq!(
            result.exit_code,
            0,
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let json: serde_json::Value = serde_json::from_slice(&result.stdout)?;
        let text = json["pages"][0]["text"].as_str().unwrap_or_default();
        let text: String = text.chars().filter(|ch| !ch.is_whitespace()).collect();
        assert!(
            text.contains("虚拟工作区模型") && text.contains(expected),
            "{json}"
        );
    }
    for (language, path, error) in [
        ("chi_sim+eng", "/work/local/models", "--allow-read"),
        ("chi_sim", "/work/absent", "chi_sim.traineddata"),
        ("../chi_sim", "/work/models", "invalid OCR language list"),
    ] {
        let result = shell
            .exec(&format!(
                "lit parse chinese-scan.pdf --ocr-language {language} --tessdata-path {path}"
            ))
            .await?;
        assert_eq!(result.exit_code, 1);
        assert!(result.stdout.is_empty());
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(stderr.contains(error), "{stderr}");
    }
    Ok(())
}
