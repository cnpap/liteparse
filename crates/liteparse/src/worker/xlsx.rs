use calamine::{DataRef, Reader, SheetType, Xlsx};
use serde_json::{Value, json};
use std::io::{self, Cursor, Write};

/// 按工作表顺序读取已保存的单元格。
/// 保留公式及其缓存结果，不执行计算。
pub(super) fn parse(input: &[u8]) -> io::Result<Vec<u8>> {
    super::archive::open(input)?;
    let mut workbook = Xlsx::new(Cursor::new(input)).map_err(io::Error::other)?;
    let names: Vec<_> = workbook
        .sheets_metadata()
        .iter()
        .filter(|sheet| sheet.typ == SheetType::WorkSheet)
        .map(|sheet| sheet.name.clone())
        .collect();
    let mut output = Vec::new();
    output.write_all(br#"{"sheets":["#)?;
    for (index, name) in names.into_iter().enumerate() {
        if index != 0 {
            output.push(b',');
        }
        output.write_all(br#"{"name":"#)?;
        serde_json::to_writer(&mut output, &name)?;
        output.write_all(br#", "cells":["#)?;
        let mut cells = workbook
            .worksheet_cells_reader(&name)
            .map_err(io::Error::other)?;
        let mut first = true;
        while let Some(cell) = cells.next_cell_with_formula().map_err(io::Error::other)? {
            if cell.value == DataRef::Empty && cell.formula.is_none() {
                continue;
            }
            if !first {
                output.push(b',');
            }
            first = false;
            let (row, column) = cell.pos;
            serde_json::to_writer(
                &mut output,
                &json!({
                    "row": u64::from(row) + 1,
                    "column": u64::from(column) + 1,
                    "value": value(cell.value),
                    "formula": cell.formula,
                }),
            )?;
            if output.len() > super::MAX_BYTES {
                return Err(io::ErrorKind::FileTooLarge.into());
            }
        }
        output.write_all(b"]}")?;
        if output.len() > super::MAX_BYTES {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
    }
    output.write_all(b"]}")?;
    Ok(output)
}

/// 将单元格缓存值写为对应的 JSON 类型。
/// 保留错误、日期和空值在文件中的含义。
fn value(value: DataRef<'_>) -> Value {
    match value {
        DataRef::Int(value) => json!(value),
        DataRef::Float(value) => json!(value),
        DataRef::Bool(value) => json!(value),
        DataRef::String(value) | DataRef::DateTimeIso(value) | DataRef::DurationIso(value) => {
            json!(value)
        }
        DataRef::SharedString(value) => json!(value),
        DataRef::DateTime(value) => json!({"excel_serial": value.as_f64()}),
        DataRef::Error(value) => json!({"error": value.to_string()}),
        DataRef::Empty => Value::Null,
    }
}
