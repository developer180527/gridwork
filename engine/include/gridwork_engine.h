// C interface to the IronCalc-based engine (engine/src/lib.rs). The workbook is an
// IronCalc UserModel, so edits made through gw_command can be undone.
// Rows and columns are 1-based. Strings returned by these functions must be
// released with gw_string_free.
#ifndef GRIDWORK_ENGINE_H
#define GRIDWORK_ENGINE_H

#include <stdbool.h>
#include <stdint.h>

typedef struct GWWorkbook GWWorkbook;

typedef enum {
    GWValueKindEmpty = 0,
    GWValueKindNumber = 1,
    GWValueKindText = 2,
    GWValueKindBoolean = 3,
    GWValueKindError = 4,
} GWValueKind;

typedef struct {
    GWValueKind kind;
    double number;
    char *_Nullable text;
} GWValue;

void gw_string_free(char *_Nullable s);

GWWorkbook *_Nullable gw_workbook_new(char *_Nullable *_Nullable error);
GWWorkbook *_Nullable gw_workbook_load_xlsx(const char *_Nonnull path, char *_Nullable *_Nullable error);
/// Loads an Excel 97-2003 (.xls) file. `left_out` receives a JSON array of features that did not come across.
GWWorkbook *_Nullable gw_workbook_load_xls(const char *_Nonnull path, char *_Nullable *_Nullable left_out, char *_Nullable *_Nullable error);
bool gw_workbook_save_xlsx(const GWWorkbook *_Nonnull wb, const char *_Nonnull path, char *_Nullable *_Nullable error);
/// Why saving would lose content from the .xlsx the workbook was read from, or NULL if
/// it would not. Free with gw_string_free.
char *_Nullable gw_workbook_save_problem(const GWWorkbook *_Nonnull wb);
void gw_workbook_free(GWWorkbook *_Nullable wb);

// Lists what an .xlsx file holds that saving would lose: {"unsupported": [names]}.
// Returns null with `error` set if the file is not a readable package.
char *_Nullable gw_xlsx_scan(const char *_Nonnull path, char *_Nullable *_Nullable error);

char *_Nonnull gw_get_input(const GWWorkbook *_Nonnull wb, uint32_t sheet, int32_t row, int32_t column);
GWValue gw_get_value(const GWWorkbook *_Nonnull wb, uint32_t sheet, int32_t row, int32_t column);

// Runs one JSON command (engine/src/commands.rs lists them). Returns
// {"result": ..., "can_undo": bool, "can_redo": bool}, or null with `error` set.
char *_Nullable gw_command(GWWorkbook *_Nonnull wb, const char *_Nonnull json, char *_Nullable *_Nullable error);

#endif
