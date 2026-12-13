//! C ABI over IronCalc for the Gridwork Swift app.
//!
//! The workbook is an IronCalc `UserModel`: the engine's own editing layer, which
//! keeps undo/redo history and recalculates after every change.
//!
//! Conventions:
//! - Rows and columns are 1-based (IronCalc's convention); the Swift side converts.
//! - Every string returned to the caller is heap-allocated here and must be released
//!   with `gw_string_free`. Strings passed in are borrowed for the call only.
//! - No call panics across the boundary: panics are caught and reported as errors.
//! - Cell reads have typed calls (`gw_get_input`, `gw_get_value`), because the grid
//!   makes many of them. Everything else goes through `gw_command`, which takes and
//!   returns JSON; see `commands.rs` for the operations.

use std::ffi::{c_char, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr;

use ironcalc_base::cell::CellValue;
use ironcalc_base::types::CellType;
use ironcalc_base::UserModel;

mod commands;
mod data;
mod files;
mod function_names;
mod render;

pub(crate) const LOCALE: &str = "en";
pub(crate) const TIMEZONE: &str = "UTC";
pub(crate) const LANGUAGE: &str = "en";

/// Opaque handle owned by the Swift side.
pub struct GWWorkbook {
    pub(crate) model: UserModel<'static>,
}

#[repr(C)]
pub enum GWValueKind {
    Empty = 0,
    Number = 1,
    Text = 2,
    Boolean = 3,
    Error = 4,
}

/// A cell's evaluated value. `text` is set for Text and Error (free it), null otherwise.
#[repr(C)]
pub struct GWValue {
    pub kind: GWValueKind,
    pub number: f64,
    pub text: *mut c_char,
}

fn to_c(s: String) -> *mut c_char {
    // Interior NULs cannot cross as C strings; drop them.
    CString::new(s.replace('\0', "")).map(CString::into_raw).unwrap_or(ptr::null_mut())
}

unsafe fn from_c(s: *const c_char) -> Option<String> {
    if s.is_null() {
        return None;
    }
    Some(CStr::from_ptr(s).to_string_lossy().into_owned())
}

unsafe fn set_error(out: *mut *mut c_char, message: String) {
    if !out.is_null() {
        *out = to_c(message);
    }
}

fn panic_message(e: Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = e.downcast_ref::<&str>() {
        format!("engine panic: {s}")
    } else if let Some(s) = e.downcast_ref::<String>() {
        format!("engine panic: {s}")
    } else {
        "engine panic".to_string()
    }
}

unsafe fn into_handle(result: std::thread::Result<Result<UserModel<'static>, String>>, error: *mut *mut c_char) -> *mut GWWorkbook {
    match result {
        Ok(Ok(model)) => Box::into_raw(Box::new(GWWorkbook { model })),
        Ok(Err(e)) => {
            set_error(error, e);
            ptr::null_mut()
        }
        Err(p) => {
            set_error(error, panic_message(p));
            ptr::null_mut()
        }
    }
}

/// Releases a string returned by this library. Null is ignored.
#[no_mangle]
pub unsafe extern "C" fn gw_string_free(s: *mut c_char) {
    if !s.is_null() {
        drop(CString::from_raw(s));
    }
}

/// A new workbook with one empty sheet. Returns null and sets `error` on failure.
#[no_mangle]
pub unsafe extern "C" fn gw_workbook_new(error: *mut *mut c_char) -> *mut GWWorkbook {
    into_handle(catch_unwind(|| UserModel::new_empty("Workbook", LOCALE, TIMEZONE, LANGUAGE)), error)
}

/// Loads an .xlsx file and evaluates it. Returns null and sets `error` on failure.
#[no_mangle]
pub unsafe extern "C" fn gw_workbook_load_xlsx(path: *const c_char, error: *mut *mut c_char) -> *mut GWWorkbook {
    let Some(path) = from_c(path) else {
        set_error(error, "no path".into());
        return ptr::null_mut();
    };
    let result = catch_unwind(|| {
        ironcalc::import::load_from_xlsx(&path, LOCALE, TIMEZONE, LANGUAGE)
            .map(|mut model| {
                model.evaluate();
                UserModel::from_model(model)
            })
            .map_err(|e| e.to_string())
    });
    into_handle(result, error)
}

/// Writes the workbook as .xlsx. Returns false and sets `error` on failure.
#[no_mangle]
pub unsafe extern "C" fn gw_workbook_save_xlsx(wb: *const GWWorkbook, path: *const c_char, error: *mut *mut c_char) -> bool {
    let (Some(wb), Some(path)) = (wb.as_ref(), from_c(path)) else {
        set_error(error, "bad arguments".into());
        return false;
    };
    // The exporter refuses to overwrite; remove any previous file first.
    let _ = std::fs::remove_file(&path);
    match catch_unwind(AssertUnwindSafe(|| ironcalc::export::save_to_xlsx(wb.model.get_model(), &path))) {
        Ok(Ok(())) => true,
        Ok(Err(e)) => {
            set_error(error, e.to_string());
            false
        }
        Err(p) => {
            set_error(error, panic_message(p));
            false
        }
    }
}

/// Lists what an .xlsx holds that saving would lose: `{"unsupported": [names]}`.
/// Returns null and sets `error` if the file is not a readable package.
#[no_mangle]
pub unsafe extern "C" fn gw_xlsx_scan(path: *const c_char, error: *mut *mut c_char) -> *mut c_char {
    let Some(path) = from_c(path) else {
        set_error(error, "no path".into());
        return ptr::null_mut();
    };
    match catch_unwind(|| files::scan_xlsx(&path)) {
        Ok(Ok(v)) => to_c(v.to_string()),
        Ok(Err(e)) => {
            set_error(error, e);
            ptr::null_mut()
        }
        Err(p) => {
            set_error(error, panic_message(p));
            ptr::null_mut()
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn gw_workbook_free(wb: *mut GWWorkbook) {
    if !wb.is_null() {
        drop(Box::from_raw(wb));
    }
}

/// What the user would see when editing the cell: the formula, or the raw value.
/// Never null; empty for an empty cell. Free with `gw_string_free`.
#[no_mangle]
pub unsafe extern "C" fn gw_get_input(wb: *const GWWorkbook, sheet: u32, row: i32, column: i32) -> *mut c_char {
    let Some(wb) = wb.as_ref() else { return to_c(String::new()) };
    let content = catch_unwind(AssertUnwindSafe(|| wb.model.get_model().get_localized_cell_content(sheet, row, column)));
    to_c(content.ok().and_then(Result::ok).unwrap_or_default())
}

/// The cell's evaluated value.
#[no_mangle]
pub unsafe extern "C" fn gw_get_value(wb: *const GWWorkbook, sheet: u32, row: i32, column: i32) -> GWValue {
    let empty = GWValue { kind: GWValueKind::Empty, number: 0.0, text: ptr::null_mut() };
    let Some(wb) = wb.as_ref() else { return empty };
    let read = catch_unwind(AssertUnwindSafe(|| {
        let model = wb.model.get_model();
        let value = model.get_cell_value_by_index(sheet, row, column)?;
        let is_error = matches!(model.get_cell_type(sheet, row, column)?, CellType::ErrorValue);
        Ok::<_, String>((value, is_error))
    }));
    match read {
        Ok(Ok((CellValue::None, _))) => empty,
        Ok(Ok((CellValue::Number(n), _))) => GWValue { kind: GWValueKind::Number, number: n, text: ptr::null_mut() },
        Ok(Ok((CellValue::Boolean(b), _))) => {
            GWValue { kind: GWValueKind::Boolean, number: if b { 1.0 } else { 0.0 }, text: ptr::null_mut() }
        }
        Ok(Ok((CellValue::String(s), is_error))) => GWValue {
            kind: if is_error { GWValueKind::Error } else { GWValueKind::Text },
            number: 0.0,
            text: to_c(s),
        },
        _ => GWValue { kind: GWValueKind::Error, number: 0.0, text: to_c("#ERROR!".into()) },
    }
}

/// Runs one JSON command (see `commands.rs`) and returns its JSON reply:
/// `{"result": …, "can_undo": bool, "can_redo": bool}`.
/// Returns null and sets `error` if the command is malformed or the engine refuses it.
#[no_mangle]
pub unsafe extern "C" fn gw_command(wb: *mut GWWorkbook, json: *const c_char, error: *mut *mut c_char) -> *mut c_char {
    let (Some(wb), Some(json)) = (wb.as_mut(), from_c(json)) else {
        set_error(error, "bad arguments".into());
        return ptr::null_mut();
    };
    match catch_unwind(AssertUnwindSafe(|| commands::run_json(&mut wb.model, &json))) {
        Ok(Ok(reply)) => to_c(reply),
        Ok(Err(e)) => {
            set_error(error, e);
            ptr::null_mut()
        }
        Err(p) => {
            set_error(error, panic_message(p));
            ptr::null_mut()
        }
    }
}

#[cfg(test)]
mod tests;
