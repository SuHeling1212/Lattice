# Lattice 0.0.1alpha · Virel 函数与使用教程

本手册覆盖当前版本的 62 个内置函数和对象方法。表中同名、不同参数个数的调用算作同一个函数。用户通过 `func` 声明的函数由各个 Program 自行定义。

## 1. 第一次运行

1. 选一个空单元格，在顶部点 **程序 → 新建**。已有 Program 可以双击打开。
2. 在编辑器写 `return 1 / 3 + 1 / 6`，按 **Ctrl / ⌘ + Enter**。该 Program 的结果为 `1/2`。
3. 按 **Ctrl / ⌘ + S** 仅保存源码。点「返回工作表」可查看选区和结果。未保存的草稿在当前会话内保留。
4. 输入 `math.`、`grid.` 或 `grid.select({[1, 1], [2, 2]}).` 会自动显示该对象的方法。**Ctrl + Space** 可主动打开列表，方向键选择，**Tab** 或 **Enter** 确认。带参数的方法会把光标放进括号里。编辑器也能根据简单赋值识别变量的方法。
5. 圆括号、方括号、花括号各有颜色。光标靠近括号时会标出配对的两端，缺少配对或括号交叉时会用红色提示。语法或运行错误有源位置时会标在对应字符附近。

网格坐标从 1 开始，顺序为列 (x)、行 (y)。矩形端点都包含在内。数组下标从 0 开始。整数和有理数是精确值，`0.1 + 0.2 == 0.3` 为真。用换行或分号分隔语句，`//` 写注释。

## 2. 两个 Program 怎样传值

假设在 `(3, 3)` 到 `(3, 6)` 填入 `120、85、160、45`。在 `(7, 3)` 创建 Program A：

```text
readings = grid.select({[3, 3], [3, 6]})
return math.sum(readings.values())
```

在 `(7, 4)` 创建 Program B：

```text
total = grid.cell(7, 3).get()
return total / 4
```

A 返回 `410`，B 返回 `205/2`。在检查器里对 A、B 都选「响应式」。把 `(3, 3)` 改成 `130`，A 更新成 `420`，B 随后更新成 `105`。方法里的实际读取也会被记录。上游失败时，仍可读取上游最近一次成功提交的结果。

传出值可以是数字、文本、布尔值、数组或自定义类实例。多个值可放进一个数组，例如 `return [total, count]`；下游先 `result = grid.cell(7, 3).get()`，再用 `result[0]` 与 `result[1]`。用户类实例按值传递，实例持有的 Cell 句柄仍指向同一格。

### 用单元格对象写入数据

在手动 Program 中先用坐标取得目标 Cell，再调用它的方法。下面把第 3 列第 3 行改为 130，并读回结果。

```text
cell = grid.cell(3, 3)
cell.set(130)
return cell.get()
```

`grid.cell(x, y)` 返回指向该位置的 Cell 句柄，取到的句柄可以用于多次读写。`set(value)` 写入，`get()` 读取，`clear()` 清空。Program 成功时提交写入，失败时撤销本次写入。Program 单元格受保护，响应式 Program 通过自己的返回值更新。

需要等待另一个 Program 的本次执行时，使用原生宿主中的 `workflow.wait(x, y)`。

## 3. 目标选择器与范围函数

坐标使用 `[列, 行]`，从 1 开始。单独的 `[1, 3]` 表示第 1 列第 3 行。矩形写成 `{[1, 1], [2, 2]}`，两个对角都包含在内，反向角点也可以。普通数组仍使用方括号，只有选择器把长度为 2 的点参数解释为坐标。

```text
targets = grid.select({[1, 1], [2, 2]}, [1, 3])
return targets.objects()
```

`objects()` 按参数顺序返回一个矩形和一个 Cell，共两个对象。`size()` 则返回展开并去重后的单元格数量，这里是 5。`grid.select([1, 1], [2, 2])` 只选两个单格。

`cells()` 按先行后列展开成 Cell 句柄数组，`values()` 按同样顺序读取单元格值，空格读作 `null`。`math.sum` 接收值数组并返回精确数值，会跳过 `null`。以下计算第 3 列第 3 至第 6 行的合计。

```text
return math.sum(grid.select({[3, 3], [3, 6]}).values())
```

`grid.select` 更新当前 Program 的目标选择器并返回选区。如果只想操作一块矩形，使用 `grid.range`，它只创建区域对象。使用 `grid.selector()` 可追加、移除和平移当前选择：

```text
grid.select({[1, 1], [1, 3]})
grid.selector().add({[3, 1], [3, 3]})
r = grid.selection()
return r.values()
```

上面返回六个位置的值，含空格的 `null`，顺序为先行后列。选区对象保存其成员；之后移动选择器，旧选区的成员仍可用于读取这些位置的最新值。

旧脚本中 `__self__`、`__selector__`、`__selection__`、`__current__` 仍分别对应 `grid.self()`、`grid.selector()`、`grid.selection()`、`grid.current()`。GUI 当前的蓝色虚线显示检查器所选 Program 的目标选择器上次成功提交的选区。

“找到对象”就是通过目标选择器取得目标。一次选择可以覆盖单个格子、矩形或多个不连续区域。用 `selection.cells()` 取得 Cell 句柄，逐个读值、查看类型或检查坐标。例如，下面遍历两块范围，求数值单元格的平均值：

```text
s = grid.selector()
s.select({[3, 3], [3, 4]})
s.add([3, 6])
targets = s.selection()
cells = targets.cells()
i = 0
total = 0
count = 0
while i < targets.size() {
    value = cells[i].get()
    if cells[i].type() == "number" {
        total = total + value
        count++
    }
    i++
}
return total / count
```

如果直接聚合，可以用 `math.average(s.selection().values())`。在工作表上先选结果空格，点 **开始 → 函数 → 平均值** 或 **求和**，再框选输入并点 **确认范围**。可以拖动框选或用 Shift 扩展矩形，Ctrl 或 ⌘ 追加单格，再用 Shift 扩展最近追加的区域。

## 4. 完整内置函数表

### grid 命名空间 · 7 个

| 函数 | 返回与用法 | 示例 |
|---|---|---|
| `grid.cell(x, y)` | 指定位置的 Cell 句柄。 | `grid.cell(3, 1).get()` |
| `grid.range(x1, y1, x2, y2)` | 矩形选区；反向角点自动规整。 | `grid.range(1, 1, 2, 3).size()` → `6` |
| `grid.select(target, ...)` | 接收一个或多个单格、矩形或已有选区，替换当前 Program 选区并返回快照。 | `grid.select({[1, 1], [2, 2]}, [1, 3]).size()` → `5` |
| `grid.selection()` | 当前独立选区的成员快照。 | `grid.selection().size()` |
| `grid.selector()` | 当前 Program 的 Selector。 | `grid.selector().move(1, 0)` |
| `grid.current()` | 唯一选中的 Cell；零个或多个时返回 `null`。 | `grid.select([2, 4]); return grid.current().y()` → `4` |
| `grid.self()` | 当前 Program 所在的 Cell。 | `grid.self().type()` → `"program"` |

旧代码中的 `grid.select(x, y)` 和 `grid.select(x1, y1, x2, y2)` 仍可运行。选择器的 `select`、`add`、`remove` 也兼容旧写法。

### workflow 命名空间 · 5 个

| 函数 | 返回与用法 |
| --- | --- |
| `workflow.input()` | 外部接口传入的 JSON 原文，未提供请求体时返回 `null`。 |
| `workflow.wait(x, y)` 或 `workflow.wait(cell)` | 等待该手动 Program 的本次运行并返回其 Virel 值。目标已在运行时加入同一次运行，否则启动一次新运行。 |
| `workflow.httpGet(url)` | 发出 HTTP 或 HTTPS GET，返回 `[状态码, UTF-8 响应体]`。 |
| `workflow.httpPost(url, body)` | 以 `application/json` 发送字符串请求体，返回 `[状态码, UTF-8 响应体]`。 |
| `workflow.json(text, path)` | 从 JSON 原文读取字段或数组项。路径是数组，字符串用于键，整数为从 0 开始的下标。空数组读取根值，缺失路径返回 `null`。 |

`workflow.json` 返回 Virel 数值、布尔值、字符串、数组或 `null`。JSON 对象返回可继续读取的 JSON 文本。十进制和科学计数法按精确数值解析。

等待和 HTTP 在原生宿主的手动模式中可用，入口可以是工作簿、API 或另一个 Program。由等待自动启动的 Program 以空输入运行。响应式 Program 的触发条件仍来自普通单元格读取。通过 `workflow.wait` 返回的值是一项直接依赖，不需要占用一个中转格。

例如，用 HTTP 读取 JSON，把其中的金额乘以 `(7, 9)` 的返回值。

```text
response = workflow.httpGet("https://api.example.com/quote")
if response[0] == 200 {
    quote = workflow.json(response[1], ["amount"])
    return quote * workflow.wait(7, 9)
}
return null
```

外部等待共用每次运行的 30 秒时限，HTTP 请求与响应体各限 64 KiB。HTTP 状态码可以直接在 Virel 判断，超时与连接失败通过错误报告。检测到自等或等待链形成环时会报告 `WorkflowDeadlock`，并附上 Program 坐标路径。下游失败会传给等待它的 Program，可用 `try … catch` 处理。

一个 Program 运行中的网格读取基于它启动时的工作簿状态。并行编辑与本次实际读取或写入的格子冲突时，会报告 `WorkflowConflict`。错误时保留上次成功的工作簿结果。外部 HTTP 调用发生后将由对方服务处理，工作簿回滚只撤销本地未提交的内容。

### math 命名空间 · 8 个

| 函数 | 返回与用法 | 示例 |
|---|---|---|
| `math.sum(values)` | 数字数组的和；跳过 `null`；空数组返回 0。 | `math.sum([2, null, 1/3])` → `7/3` |
| `math.average(values)` | 数值项的精确算术平均值；跳过空值、文本、布尔值和其他非数值项；没有数值时报 `DivisionByZero`。 | `math.average([2, null, "说明", 3])` → `5/2` |
| `math.sort(values)` | 返回升序的新数组，原数组不变；只接受全数值或全文本的数组，空数组可用。 | `math.sort([3, 1, 2])` → `[1, 2, 3]` |
| `math.product(values)` | 数字数组的积；跳过 `null`；空数组返回 1。 | `math.product([2, 3/4])` → `3/2` |
| `math.pow(base, exponent)` | 精确整数次幂；允许负指数；零的负次幂报错。 | `math.pow(2, -3)` → `1/8` |
| `math.abs(value)` | 绝对值。 | `math.abs(-2/3)` → `2/3` |
| `math.min(a, b)` | 两个数字中较小的。 | `math.min(1/4, 1/5)` → `1/5` |
| `math.max(a, b)` | 两个数字中较大的。 | `math.max(1/4, 1/5)` → `1/4` |
| `math.factorial(n)` | 非负整数阶乘；0 的阶乘为 1。 | `math.factorial(6)` → `720` |

`math.sum` 和 `math.product` 遇到文本或布尔值会报类型错误。阶乘和幂受资源预算约束。

### Cell · 18 个方法

先用 `c = grid.cell(2, 1)` 取得句柄。多个变量持有同一个 Cell 句柄时会读写同一位置。坐标、值和类型都通过方法读取，例如 `c.x()` 和 `c.get()`。Cell 的成员以方法调用的形式访问。

| 方法 | 返回与用法 | 示例 |
|---|---|---|
| `c.get()` | 普通格的值或 Program 最后一次成功提交的返回值；空格或尚无结果时是 `null`。 | `return c.get()` |
| `c.set(value)` | 在手动 Program 中写普通格，返回 `null`；`set(null)` 清空该格。 | `c.set(1/2)` |
| `c.clear()` | 在手动 Program 中清空普通格，返回 `null`。 | `c.clear()` |
| `c.x()` | 列坐标。 | `c.x()` → `2` |
| `c.y()` | 行坐标。 | `c.y()` → `1` |
| `c.type()` | 类型字符串。 | `c.set(true); return c.type()` → `"bool"` |
| `c.empty()` | 判断格子是否为空。Program 即使返回 `null` 也仍是 Program。 | `c.clear(); return c.empty()` → `true` |
| `c.offset(dx, dy)` | 返回相对位置的 Cell。两个偏移量都须为整数。 | `c.offset(1, 2)` 指向 `(3, 3)` |
| `c.fillColor()` | 自定义填充色，采用 `#RRGGBB` 格式。未设置时返回 `null`。 | `c.fillColor()` → `"#FFD966"` |
| `c.textColor()` | 自定义文字颜色，采用 `#RRGGBB` 格式。未设置时返回 `null`。 | `c.textColor()` → `"#203040"` |
| `c.fontSize()` | 自定义字号，未设置时返回 `null`（默认显示为 13 px）。 | `c.fontSize()` → `18` |
| `c.source()` | 已保存的程序源码。普通单元格返回 `null`。 | `grid.self().source()` |
| `c.status()` | 程序执行状态。普通单元格返回 `null`。 | `grid.self().status()` → `"running"` |
| `c.mode()` | 程序的执行模式，返回 `"manual"` 或 `"reactive"`。普通格返回 `null`。 | `c.mode()` |
| `c.setFillColor(color)` | 设置填充色，传 `null` 恢复默认。 | `c.setFillColor("#FFD966")` |
| `c.setTextColor(color)` | 设置文字色，传 `null` 恢复默认。 | `c.setTextColor("#203040")` |
| `c.setFontSize(size)` | 设置 8–72 的整数字号；传 `null` 恢复默认。 | `c.setFontSize(18)` |
| `c.setType(type)` | 转换类型，可用 `"empty"`、`"number"`、`"string"`（亦可写 `"text"`）、`"bool"` 或 `"program"`。 | `c.setType("string")` |
| `c.setSource(source)` | 保存另一个程序格的源码。保存后的状态为 `pending`。 | `c.setSource("return 42")` |
| `c.setMode(mode)` | 设置另一个程序格的模式。切换到响应式后自动执行一次，建立依赖。 | `c.setMode("reactive")` |

`type()` 可返回 `"empty"`、`"number"`、`"bool"`、`"string"`、`"array"`、`"object"` 或 `"program"`。普通写入不会覆盖 Program 单元格。

`status()` 返回 `"idle"`、`"pending"`、`"running"`、`"waiting"` 或 `"failed"`。在自己的程序里读取自身状态时返回 `"running"`，读取其他程序时取本次运行可见的状态。颜色、源码、状态和模式的读取属于元数据查询。单独更改颜色、保存源码或改变状态不会因为这些读取而触发响应式重算。

写入方法用于手动程序。颜色、类型、源码和模式改动随手动程序成功提交，运行失败时一起撤销。可在同一次运行中读取暂存的改动。已有内容会按界面的规则转换。要把普通格变成程序格，先保证它为空，再调用 `setType("program")`。转换正在运行或等待的程序格、修改其源码或者模式都会报错。

```text
target = grid.cell(3, 2)
target.setType("empty")
target.setType("program")
target.setSource("return grid.cell(1, 1).get() * 2")
target.setFillColor("#FFD966")
target.setMode("reactive")
```

响应式程序会在上一次运行读取的单元格值发生变化时自动重跑。例如上面的程序读取 `(1, 1)`，它的值更新后，`(3, 2)` 自动重算。手动程序按需运行。

### Selection · 17 个方法

先用 `r = grid.range(1, 1, 2, 2)`。矩形和不连续集合均可作为选区；矩阵操作需要成员组成完整矩形。

| 方法 | 返回与用法 | 示例 |
|---|---|---|
| `r.objects()` | 对象数组。显式传入的矩形和单格按原顺序保留。 | `grid.select({[1, 1], [2, 2]}, [1, 3]).objects()[0].width()` → `2` |
| `r.size()` | 展开并去重后的单元格数量。 | `r.size()` → `4` |
| `r.empty()` | 是否没有成员。 | `r.difference(r).empty()` → `true` |
| `r.cells()` | 按行列顺序返回 Cell 句柄数组。 | `r.cells()[2]` 指向 `(1, 2)` |
| `r.values()` | 按相同顺序返回值数组，空格就是 `null`。 | `math.sum(r.values())` |
| `r.contains(cell)` | 是否包含该 Cell。 | `r.contains(grid.cell(2, 2))` → `true` |
| `r.union(other)` | 并集。 | `r.union(grid.range(2, 1, 3, 2)).size()` → `6` |
| `r.intersection(other)` | 交集。 | `r.intersection(grid.range(2, 1, 3, 2)).size()` → `2` |
| `r.difference(other)` | 差集，保留只在 r 中的成员。 | `r.difference(grid.range(2, 1, 3, 2)).size()` → `2` |
| `r.offset(dx, dy)` | 返回平移后的选区。 | `r.offset(2, 0).contains(grid.cell(3, 1))` → `true` |
| `r.bounds()` | 返回覆盖成员的最小矩形；空选区返回 `null`。 | `r.bounds().width()` → `2` |
| `r.fill(value)` | 在手动 Program 中把同一个值批量写到所有成员，返回 `null`。 | `r.fill(0)` |
| `r.clear()` | 在手动 Program 中清空成员的值，返回 `null`。 | `r.clear()` |
| `r.width()` | 矩形的列数。 | `r.width()` → `2` |
| `r.height()` | 矩形的行数。 | `r.height()` → `2` |
| `r.matrix()` | 按行返回二维数组。 | `r.matrix()[1][0]` 读取第 2 行第 1 列 |
| `r.setMatrix(rows)` | 在手动 Program 中写入与矩形等尺寸的二维数组，返回 `null`。 | `r.setMatrix([[1, 2], [3, 4]])` |

并、交、差与平移返回新选区。显式目标的并集和平移保留分组，交集和差集按单格返回。显式目标选区的相等判断包含对象类型和顺序。批量写入遇到受保护的 Program 或矩阵形状错误时，不会写入一半。

### Selector（目标选择器）· 7 个方法

先用 `s = grid.selector()` 取得当前 Program 的选择器。修改方法返回 `null`。如果需要同时取得新选区，用 `grid.select(...)`。

| 方法 | 返回与用法 | 示例 |
|---|---|---|
| `s.select(target, ...)` | 替换选择。 | `s.select({[1, 1], [2, 2]})` |
| `s.add(target, ...)` | 把目标并入选择。 | `s.add([5, 1])` |
| `s.remove(target, ...)` | 从选择中减去目标覆盖的单元格。 | `s.remove([1, 1])` |
| `s.move(dx, dy)` | 平移整个当前选择，偏移量可以为负整数。 | `s.move(1, 0)` |
| `s.clear()` | 取消全部选择，格中数据保留。 | `s.clear()` |
| `s.current()` | 唯一选中的 Cell，或 `null`。 | `s.select([2, 1]); return s.current().x()` → `2` |
| `s.selection()` | 返回当前选区成员快照。 | `r = s.selection(); s.move(1, 0); return r.values()` |

## 5. 自定义函数、类和错误处理

程序内部需要复用计算时，可在顶层声明函数。同名函数和类方法支持按参数数量重载。类支持 `private`、`public`、`init`、`this`、`extends` 和 `super`。以下示例把选区封装为一个对象：

```text
func average(total, count) {
    return total / count
}

class Readings {
    private region = null
    init(region) { this.region = region }
    func total() { return math.sum(this.region.values()) }
}

data = new Readings(grid.select({[3, 3], [3, 6]}))
return average(data.total(), 4)
```

`a = b` 对数组和自定义实例执行值复制。`a link b` 让名称 `a` 跟随名称 `b`，对 `a` 的赋值会写到其目标。链式别名禁止形成循环。

```text
try {
    return 1 / 0
} catch (e) {
    return [e.type, e.message, e.line, e.column]
}
```

这会返回包含 `DivisionByZero`、错误消息和源位置的数组。语法错误在提交时由解析器报告；执行资源耗尽会直接终止本次运行。未捕获错误会撤销本次执行的网格写入和选区变更；上次成功结果继续可读。

### 跨工作表

`grid.cell(x, y, sheetId)` 和 `grid.range(x1, y1, x2, y2, sheetId)` 使用稳定的正整数工作表 ID。省略后一参数时使用当前 Program 所在表。用 `grid.sheetId()` 或 `cell.sheetId()` 读取 ID。跨表读取会跟踪依赖；改表名或顺序不会影响引用，删除工作表会使引用报错。
