//! The sheets of a spreadsheet, each written out as text.
//!
//! An agent told only where an Excel file is cannot read it as it reads a text file: it has
//! to write a program to take it apart first, if the machine has anything to run one with.
//! So when one is kept, each of its sheets is written out here as CSV, to be kept beside it
//! and read as any text is. What a cell shows is kept, not the formula behind it.

use std::io::Cursor;

use calamine::{Data, Reader, open_workbook_auto_from_rs};

/// The most sheets written out of one file.
pub const MOST: usize = 30;

/// The most text written out of one sheet, in bytes. A longer sheet is cut at a whole row.
const LARGEST: usize = 2 * 1024 * 1024;

/// One sheet as text.
#[derive(Debug, PartialEq, Eq)]
pub struct Sheet {
    /// What the sheet is called in the file.
    pub name: String,
    /// Its rows as CSV.
    pub text: String,
    /// Whether it had more rows than were written out.
    pub cut: bool,
}

/// The sheets of the spreadsheet with `bytes` in it that have anything in them, in order: an
/// Excel file, old or new, or an OpenDocument one. None if it is not a spreadsheet. This can
/// take seconds, and is not to be run where others are waiting.
pub fn made(bytes: &[u8]) -> Vec<Sheet> {
    // A new Excel or OpenDocument file is an archive, an old Excel one a compound file.
    if !bytes.starts_with(b"PK\x03\x04") && !bytes.starts_with(b"\xd0\xcf\x11\xe0") {
        return Vec::new();
    }
    let Ok(mut book) = open_workbook_auto_from_rs(Cursor::new(bytes)) else {
        return Vec::new();
    };
    let mut sheets = Vec::new();
    for name in book.sheet_names() {
        if sheets.len() == MOST {
            break;
        }
        let Ok(range) = book.worksheet_range(&name) else {
            continue;
        };
        let (mut text, mut cut) = (String::new(), false);
        for row in range.rows() {
            let line = row.iter().map(cell).collect::<Vec<_>>().join(",");
            if text.len() + line.len() + 1 > LARGEST {
                cut = true;
                break;
            }
            text.push_str(&line);
            text.push('\n');
        }
        if !text.trim_matches(|c| c == ',' || c == '\n').is_empty() {
            sheets.push(Sheet { name, text, cut });
        }
    }
    sheets
}

/// What a cell shows, as a field of CSV.
fn cell(data: &Data) -> String {
    let shown = match data {
        Data::DateTime(when) if when.is_datetime() => {
            let (year, month, day, hour, minute, second, _) = when.to_ymd_hms_milli();
            if (hour, minute, second) == (0, 0, 0) {
                format!("{year:04}-{month:02}-{day:02}")
            } else {
                format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}")
            }
        }
        other => other.to_string(),
    };
    if shown.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", shown.replace('"', "\"\""))
    } else {
        shown
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::pictures::tests::archive;

    /// An Excel file with two sheets in it, the second of them empty, and a date in the first.
    pub(crate) fn workbook() -> Vec<u8> {
        archive(&[
            (
                "[Content_Types].xml",
                br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/></Types>"#,
            ),
            (
                "_rels/.rels",
                br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#,
            ),
            (
                "xl/workbook.xml",
                br#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Sales" sheetId="1" r:id="rId1"/><sheet name="Empty" sheetId="2" r:id="rId2"/></sheets></workbook>"#,
            ),
            (
                "xl/_rels/workbook.xml.rels",
                br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/><Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#,
            ),
            (
                "xl/styles.xml",
                br#"<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><cellXfs count="2"><xf numFmtId="0"/><xf numFmtId="14"/></cellXfs></styleSheet>"#,
            ),
            (
                "xl/worksheets/sheet1.xml",
                br#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Region</t></is></c><c r="B1" t="inlineStr"><is><t>Sold, in all</t></is></c><c r="C1" t="inlineStr"><is><t>On</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>North</t></is></c><c r="B2"><v>1250.5</v></c><c r="C2" s="1"><v>46000</v></c></row></sheetData></worksheet>"#,
            ),
            (
                "xl/worksheets/sheet2.xml",
                br#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData/></worksheet>"#,
            ),
        ])
    }

    #[test]
    fn each_sheet_with_anything_in_it_is_written_out_as_csv() {
        assert_eq!(
            made(&workbook()),
            vec![Sheet {
                name: "Sales".to_owned(),
                text: "Region,\"Sold, in all\",On\nNorth,1250.5,2025-12-09\n".to_owned(),
                cut: false,
            }]
        );
    }

    #[test]
    fn a_file_that_is_no_spreadsheet_has_no_sheets() {
        assert!(made(b"%PDF-1.7 the quarter's numbers").is_empty());
        assert!(made(&archive(&[("word/document.xml", b"<w:document/>")])).is_empty());
    }
}
