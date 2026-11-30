# Virel quick guide

1. Select an empty cell, then choose **Program → New**. Double-click an existing program cell to open its editor.
2. Enter `return 1 / 3 + 1 / 6`. Press **Ctrl / ⌘ + Enter** to run it. The result is the exact fraction `1/2`.
3. Press **Ctrl / ⌘ + S** to save the source, or choose **Back to worksheet** to inspect the output and its dependencies.
4. Type `grid.`, `math.`, or `grid.select({[1, 1], [2, 2]}).` for completion. Press **Ctrl + Space** to show suggestions on demand and **Tab** or **Enter** to accept. The editor highlights matching brackets and flags mismatches in red.

Grid coordinates are **column, row**, starting at 1. Array indexes start at 0. Separate statements with a newline or semicolon. Use `//` for comments.

## Cell objects

`grid.cell(x, y)` gives you a handle to a particular cell. A handle follows the cell's contents as they change. `grid.self()` returns the current program cell, and `selection.cells()` returns an array of cell handles.

A cell handle exposes twenty methods. Use method calls such as `c.x()` to access the cell.

| Method | Meaning |
|---|---|
| `c.get()` | Read the cell value or the program's last successful result. Returns `null` for an empty cell or a program with no successful result. |
| `c.x()` | Read its column number, starting at 1. |
| `c.y()` | Read its row number, starting at 1. |
| `c.type()` | Read its type as a string. |
| `c.empty()` | Check whether its type is `"empty"`. A program cell keeps its type even when it returns `null`. |
| `c.set(value)` | Write a value to a regular cell from a manual program. Returns `null`. |
| `c.clear()` | Clear a regular cell from a manual program. Returns `null`. |
| `c.offset(dx, dy)` | Get the cell at a relative column and row. Both offsets must be integers. |
| `c.fillColor()` | Read the custom fill color as `#RRGGBB`, or `null` if the cell uses the default. |
| `c.textColor()` | Read the custom text color as `#RRGGBB`, or `null` if the cell uses the default. |
| `c.fontSize()` | Read the custom font size, or `null` for the default 13 px. |
| `c.source()` | Read the saved source of a program cell, or `null` for a regular cell. |
| `c.status()` | Read the program execution status, or `null` for a regular cell. |
| `c.mode()` | Read `"manual"` or `"reactive"`, or `null` for a regular cell. |
| `c.setFillColor(color)` | Set the fill color with `#RRGGBB`, or use `null` to reset it. |
| `c.setTextColor(color)` | Set the text color with `#RRGGBB`, or use `null` to reset it. |
| `c.setFontSize(size)` | Set an integer font size from 8 to 72, or pass `null` to reset it. |
| `c.setType(type)` | Convert to `"empty"`, `"number"`, `"string"` (or `"text"`), `"bool"`, or `"program"`. A new program requires an empty cell. |
| `c.setSource(source)` | Save new source for another program cell. Its status becomes pending. |
| `c.setMode(mode)` | Set another program to `"manual"` or `"reactive"`. Switching to reactive runs the program once when the edits commit. |

`type()` can return `"empty"`, `"number"`, `"bool"`, `"string"`, `"array"`, `"object"`, or `"program"`.

`status()` can return `"idle"`, `"pending"`, `"running"`, `"waiting"`, or `"failed"`. A program reading its own status sees `"running"`. Reads of color, saved source, status, and mode are read-only metadata lookups and do not create reactive dependencies.

A manual program can stage all these writes and read them back in the same run. The writes commit on success and are discarded on failure. A running or waiting program cannot be converted or have its source or execution mode replaced.

## Selections and calculations

A target can be a coordinate such as `[1, 3]` or a rectangle such as `{[1, 1], [2, 2]}`. A rectangle includes both corners. Pass multiple targets to `grid.select` to replace the program's target selection and get back the resulting selection.

```text
readings = grid.select({[3, 3], [3, 6]}, [4, 3])
return math.average(readings.values())
```

- `readings.objects()` returns the original target objects.
- `readings.cells()` expands them into distinct cell handles in row order.
- `readings.values()` reads their values in the same order. Empty cells contribute `null`.
- `math.sum(values)` adds the numbers. `math.average(values)` computes their arithmetic mean. Sum skips `null` and rejects other nonnumeric values. Average skips nonnumeric values and requires at least one number.

For a calculation without typing code, select an empty result cell, choose **Home → Sum** or **Home → Functions → Average**, and then select and confirm the input range.

## Programs and dependencies

A program can consume another program's last successful result with `grid.cell(x, y).get()`. Choose **Reactive** in the inspector to rerun when a cell read by the program changes. A manual program can write ordinary cells with `set()` or `clear()`. When the program fails, its pending writes are discarded.

The inspector shows the program's current mode, last successful result, target selection, recorded reads, and downstream dependents.

### Worksheet references

Use `grid.cell(x, y, sheetId)` or `grid.range(x1, y1, x2, y2, sheetId)` to reference a worksheet by its stable ID. Omit the last argument to use the Program's own worksheet. `grid.sheetId()` returns the running Program's sheet ID, and `cell.sheetId()` returns a cell's sheet ID.
