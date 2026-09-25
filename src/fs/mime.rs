use std::path::Path;

/// ファイルパスおよびデータ内容から Content-Type (MIME タイプ) を自動判定します。
///
/// 判定順序:
/// 1. バイト列のマジックナンバー検査 (Linux の file コマンド相当: `infer` クレート)
/// 2. ファイル拡張子による推定 (`mime_guess` クレート)
/// 3. 有効な UTF-8 テキストかどうかの判定 (`text/plain; charset=utf-8`)
/// 4. フォールバック: `application/octet-stream`
pub fn detect_content_type(file_path: &str, data: &[u8]) -> String {
    // 1. マジックナンバー検査 (画像、動画、PDF、ZIP 等のバイナリ形式を高精度判定)
    if !data.is_empty() {
        if let Some(inferred) = infer::get(data) {
            let mime = inferred.mime_type();
            // infer が特定できた場合は採用
            if mime != "application/octet-stream" {
                return mime.to_string();
            }
        }
    }

    // 2. 拡張子ベースの判定 (JSON, CSV, HTML, YAML, Markdown 等のテキスト系フォーマットを補完)
    let path = Path::new(file_path);
    if let Some(guessed) = mime_guess::from_path(path).first_raw() {
        return guessed.to_string();
    }

    // 3. プレーンテキスト検査 (拡張子がなくとも UTF-8 として有効ならテキストとみなす)
    if !data.is_empty() && std::str::from_utf8(data).is_ok() {
        return "text/plain; charset=utf-8".to_string();
    }

    // 4. フォールバック
    "application/octet-stream".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_detect_png_magic_bytes() {
        // PNG magic bytes: \x89PNG\r\n\x1a\n
        let png_bytes = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00];
        // 拡張子が txt でもマジックバイトで image/png と正しく判定されること
        let ct = detect_content_type("sample.txt", &png_bytes);
        assert_eq!(ct, "image/png");
    }

    #[test]
    fn test_detect_jpeg_magic_bytes() {
        // JPEG magic bytes: \xFF\xD8\xFF
        let jpeg_bytes = [0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0x4A, 0x46, 0x49, 0x46];
        let ct = detect_content_type("image.bin", &jpeg_bytes);
        assert_eq!(ct, "image/jpeg");
    }

    #[test]
    fn test_detect_pdf_magic_bytes() {
        // PDF magic bytes: %PDF-
        let pdf_bytes = b"%PDF-1.4 sample content";
        let ct = detect_content_type("doc.bin", pdf_bytes);
        assert_eq!(ct, "application/pdf");
    }

    #[test]
    fn test_detect_extension_json() {
        let json_data = br#"{"key": "value"}"#;
        let ct = detect_content_type("config.json", json_data);
        assert_eq!(ct, "application/json");
    }

    #[test]
    fn test_detect_extension_csv() {
        let csv_data = b"id,name,value\n1,test,100\n";
        let ct = detect_content_type("data.csv", csv_data);
        assert_eq!(ct, "text/csv");
    }

    #[test]
    fn test_detect_extension_markdown() {
        let md_data = b"# Title\nSome notes\n";
        let ct = detect_content_type("README.md", md_data);
        assert_eq!(ct, "text/markdown");
    }

    #[test]
    fn test_detect_no_extension_utf8_text() {
        let text_data = "こんにちは、世界！".as_bytes();
        let ct = detect_content_type("unnamed_note", text_data);
        assert_eq!(ct, "text/plain; charset=utf-8");
    }

    #[test]
    fn test_detect_no_extension_unknown_binary() {
        let binary_data = [0x00, 0x01, 0x02, 0xFF, 0xFE, 0xFD];
        let ct = detect_content_type("unknown_blob", &binary_data);
        assert_eq!(ct, "application/octet-stream");
    }

    #[test]
    fn test_detect_empty_file() {
        assert_eq!(detect_content_type("empty.txt", b""), "text/plain");
        assert_eq!(detect_content_type("empty", b""), "application/octet-stream");
    }
}
