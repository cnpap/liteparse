# LiteParse Foundation plugin

Build both workers from the LiteParse checkout. Install the two executables
and libpdfium.so at absolute, deployment-owned paths. Linux needs bubblewrap
with user namespace support, util-linux prlimit, and a merged /usr layout.
Office conversion also needs LibreOffice Writer, Calc and Impress.

    cargo build --locked -p liteparse --no-default-features --bin lit-convert --bin lit-parse-worker

Add `liteparse-foundation` from this repository to the application that already
uses Foundation Bash. Register `LiteParsePlugin` in `SessionOptions.plugins` and
provide absolute paths to both executables and libpdfium.so. Clones share the
plugin's concurrency limit.

```toml
liteparse-foundation = { git = "https://github.com/cnpap/liteparse.git" }
```

```rust,ignore
use liteparse_foundation::LiteParsePlugin;
use std::path::PathBuf;

let plugin = LiteParsePlugin::new(
    PathBuf::from("/opt/liteparse/lit-convert"),
    PathBuf::from("/opt/liteparse/lit-parse-worker"),
    PathBuf::from("/opt/liteparse/deps/libpdfium.so"),
)?;
```

    lit parse /work/sample.pdf | cat
    lit parse report.docx --output result.json
    lit parse report.docx --page 1 --output page.png

The command returns JSON by default. With --page, it renders a single 1-based
page as PNG and requires --output. Both user paths resolve through the active
Foundation Session. For DOC, DOCX, XLS, XLSX, PPT and PPTX the converter receives authorized
input over stdin and returns PDF over stdout. The converter stages the input in an
anonymous Linux memory file and mounts it read-only in the sandbox. The
profile and intermediate PDF stay on a 128 MiB job tmpfs. Its separate
/tmp tmpfs also has a 128 MiB limit. Both disappear with the sandbox.
LibreOffice runs in its own network and PID namespaces.

PDFium and image decoding run in a fresh sandboxed parser process. The parser
receives bytes and returns JSON or PNG over pipes. It has separate network and PID
namespaces and a bounded writable tmpfs. Both stages have wall-clock timeouts
and per-process CPU and address-space limits. Document output describes
rendered pages and their text positions.

## Structured documents

    lit parse report.docx --structured | cat
    lit parse sheet.xlsx --structured | cat
    lit parse sheet.xlsx --structured --output result.json

DOCX JSON preserves main-body paragraphs, style IDs, and tables in document
order, including paragraphs and nested tables inside cells. Headers, footers,
comments, drawings and layout are outside this output. The worker reads only
local package content and does not fetch external links.

XLSX JSON lists worksheets in
file order and sparse cells with 1-based row and column numbers, typed values,
and formula text. Formula values come from the file cache and may be null.
The worker does not evaluate formulas or follow external links. The archive
limit is 4096 entries and 64 MiB of expanded data. Input and output each have
a 16 MiB limit. Page extraction continues to use the LibreOffice layout path.

## Offline OCR

Build the parser with Tesseract support. Place the language files under a
readable virtual workspace directory. For example, put both
chi_sim.traineddata and eng.traineddata under /work/models, then run:

    lit parse /work/scan.pdf --ocr-backend tesseract --ocr-language chi_sim+eng --tessdata-path /work/models

The active Foundation session checks read access to each selected model.
Only those files are staged and mounted read-only in the worker. The worker
runs offline. Without a model directory, extraction uses the PDF text layer.

    cargo build --locked -p liteparse --no-default-features --features tesseract --bin lit-parse-worker

The tests need both model files. Set LITEPARSE_TEST_TESSDATA to their fixture
source directory to override /usr/share/tesseract-ocr/5/tessdata. Tests copy
them into the local and S3 workspace mounts before launching Bash.

Apply memory, CPU, and task limits to the Foundation service's Linux cgroup
if the deployment needs a shared budget across all descendants. For example,
the document integration test passed in a systemd user scope with
MemoryMax=3G, CPUQuota=200%, and TasksMax=64. Size these limits for the actual
service and its concurrent workloads.

Run the sandbox and Foundation Bash integration tests from the LiteParse checkout:

    cargo test --locked --manifest-path integrations/foundation/Cargo.toml

Set `LITEPARSE_TEST_BIN` to the directory containing the built workers and
`deps/libpdfium.so` before running the integration tests. The Bash test also
needs LibreOffice, bubblewrap, prlimit, and Tesseract's `eng` and `chi_sim`
models. Set `LITEPARSE_TEST_TESSDATA` to use a different model directory.
