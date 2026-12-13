#!/usr/bin/env python3
"""Writes the .xlsx test corpus in engine/tests/corpus/.

Each file holds features IronCalc does not model itself, so the engine tests can
check that saving carries them over and that their cell references follow edits.
The files are committed; run this only to change or add to them:

    python3 -m venv /tmp/venv && /tmp/venv/bin/pip install openpyxl
    /tmp/venv/bin/python scripts/make-corpus.py
"""
import io
import os
import zipfile

from openpyxl import Workbook
from openpyxl.chart import BarChart, Reference
from openpyxl.comments import Comment
from openpyxl.packaging.custom import StringProperty
from openpyxl.worksheet.datavalidation import DataValidation
from openpyxl.worksheet.table import Table, TableStyleInfo

OUT = os.path.join(os.path.dirname(__file__), "..", "engine", "tests", "corpus")


def features():
    wb = Workbook()
    wb.properties.creator = "Corpus Author"
    wb.properties.title = "Feature corpus"
    wb.custom_doc_props.append(StringProperty(name="Project", value="Gridwork"))

    data = wb.active
    data.title = "Data"
    data.sheet_properties.tabColor = "1F77B4"
    data.append(["Region", "Product", "Units", "Price"])
    rows = [
        ("North", "Apples", 120, 1.5), ("North", "Pears", 80, 2.0), ("South", "Apples", 200, 1.4),
        ("South", "Plums", 45, 3.1), ("East", "Pears", 60, 2.2), ("East", "Apples", 150, 1.6),
        ("West", "Plums", 30, 3.0), ("West", "Pears", 95, 2.1), ("North", "Plums", 70, 2.9),
        ("South", "Pears", 110, 2.0),
    ]
    for r in rows:
        data.append(list(r))
    table = Table(displayName="Sales", ref="A1:D11")
    table.tableStyleInfo = TableStyleInfo(name="TableStyleMedium2", showRowStripes=True)
    data.add_table(table)
    data.freeze_panes = "A2"

    lists = wb.create_sheet("Lists")
    for i, v in enumerate(["Open", "Closed", "Waiting"], start=1):
        lists.cell(row=i, column=1, value=v)

    status = DataValidation(type="list", formula1="Lists!$A$1:$A$3", allow_blank=True)
    status.add("E2:E11")
    data.add_data_validation(status)
    units = DataValidation(type="whole", operator="between", formula1="0", formula2="1000")
    units.add("C2:C11")
    units.add("G5")
    data.add_data_validation(units)

    data["B3"].comment = Comment("Check this product", "Corpus Author")
    data["D7"].comment = Comment("Price changed", "Corpus Author")

    chart = BarChart()
    chart.title = "Units"
    chart.add_data(Reference(data, min_col=3, min_row=1, max_row=11), titles_from_data=True)
    chart.set_categories(Reference(data, min_col=2, min_row=2, max_row=11))
    data.add_chart(chart, "H2")

    for r in range(13, 16):
        data.cell(row=r, column=1, value=f"detail {r}")
    data.row_dimensions.group(13, 15, outline_level=1)
    data.column_dimensions.group("F", "G", outline_level=1)

    data.page_setup.orientation = "landscape"
    data.page_margins.left = 0.4
    data.oddHeader.center.text = "Sales report"
    data.oddFooter.right.text = "Page &P"
    data.print_title_rows = "1:1"
    data.print_area = "A1:D11"
    data.protection.sheet = True

    data["B12"].hyperlink = "https://example.com"
    data["B12"].value = "Example"
    data.merge_cells("A17:B17")

    log = wb.create_sheet("Log")
    log.append(["When", "Who", "What"])
    for i in range(2, 21):
        log.append([f"2026-01-{i:02d}", "pat", f"entry {i}"])
    log.auto_filter.ref = "A1:C20"
    log.auto_filter.add_sort_condition("B2:B20")

    buf = io.BytesIO()
    wb.save(buf)
    return excel_markup(buf.getvalue())


def excel_markup(xlsx):
    """Adds what Excel writes and openpyxl does not: an x14 validation in extLst
    (cross-sheet list), xr:uid attributes and mc:Ignorable on the root."""
    src = zipfile.ZipFile(io.BytesIO(xlsx))
    out = io.BytesIO()
    dst = zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED)
    for item in src.infolist():
        data = src.read(item.filename)
        if item.filename == "xl/worksheets/sheet1.xml":
            xml = data.decode()
            xml = xml.replace(
                "<worksheet ",
                '<worksheet xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" '
                'xmlns:x14ac="http://schemas.microsoft.com/office/spreadsheetml/2009/9/ac" '
                'xmlns:xr="http://schemas.microsoft.com/office/spreadsheetml/2014/revision" '
                'mc:Ignorable="x14ac xr" xr:uid="{00000000-0001-0000-0000-000000000000}" ',
                1,
            )
            ext = (
                '<extLst><ext uri="{CCE6A557-97BC-4b89-ADB6-D9C93CAAB3DF}" '
                'xmlns:x14="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main">'
                '<x14:dataValidations count="1" xmlns:xm="http://schemas.microsoft.com/office/excel/2006/main">'
                '<x14:dataValidation type="list" allowBlank="1" showInputMessage="1" showErrorMessage="1" '
                'xr:uid="{11111111-2222-3333-4444-555555555555}">'
                "<x14:formula1><xm:f>Lists!$A$1:$A$3</xm:f></x14:formula1>"
                "<xm:sqref>F2:F11</xm:sqref></x14:dataValidation></x14:dataValidations></ext></extLst>"
            )
            xml = xml.replace("</worksheet>", ext + "</worksheet>")
            data = xml.encode()
        dst.writestr(item, data)
    dst.close()
    return out.getvalue()


def main():
    os.makedirs(OUT, exist_ok=True)
    with open(os.path.join(OUT, "features.xlsx"), "wb") as f:
        f.write(features())
    print("wrote", os.path.normpath(os.path.join(OUT, "features.xlsx")))


if __name__ == "__main__":
    main()
