# Lattice 0.0.1alpha

Lattice 把电子表格的二维网格用作 Virel 程序的运行和交互空间。同一个 Rust 工作簿内核用于命令行、浏览器图形原型和 Tauri 桌面入口。

## 图形界面

Lattice 是可运行工作流的工作簿。输入、Program 和输出都留在工作表上。Program 的返回值可以传给正在等待的另一个 Program，也可以触发原有的响应式单元格。

`gui/dist/index.html` 可直接在浏览器中打开，使用内置 Rust WebAssembly 离线运行。要使用 HTTP 请求、外部 API 和跨 Program 等待，请启动原生工作簿宿主。

- 双击空格或按 F2 开始原位编辑。也可以在上方输入栏指定文本、精确数值、布尔值或清空。
- 拖动框选或用 Shift 扩展矩形选区，Ctrl 或 ⌘ 追加单格，再按 Shift 扩展最近追加的区域。先选结果空格，再点「开始 → 函数 → 求和 / 平均值」，框选输入并点「确认范围」。
- 点行号或列号选中整行或整列。拖动行号下边缘或列号右边缘调整尺寸，双击边缘恢复默认尺寸。
- 「开始」的颜色菜单包含填充色和文字色，同一工具栏可以修改当前值的类型。选中 Program 会切换到 Program 选项卡。用「移除 Program」会清空程序和返回值并保留颜色。
- 用「文件 → 导出为 PDF」选择当前工作表或当前选区，设置纸张、方向、边距、缩放、网格线、行列坐标和是否每页重复首行。预览确认后，从系统打印界面保存为 PDF。整表从已使用的范围导出。多段选区的间隙保留空白。PDF 使用当前已提交的单元格值与 Program 结果，不执行工作流。
- 在顶部「Program」选项卡打开全屏编辑器，或双击 Program 单元格。选择「运行」会先验证并提交改过的源码。蓝色虚线显示该 Program 自己提交的选择器，执行日志记录成功结果与失败原因。
- 顶部可开关检查器和日志，拖动检查器左边缘或日志上边缘可调整宽度和高度。滚轮或触屏拖动可连续滚动网格，Shift + 滚轮横向移动。
- 浏览器独立版的底部可新建和删除工作表。每张表有独立的数据、Program 和日志，页面刷新后恢复示例工作表。原生工作簿宿主和 HTTP API 使用一张工作表。

从源码构建浏览器版本时，在本目录运行：

```sh
rustup target add wasm32-unknown-unknown
cargo build --release --locked --lib --target wasm32-unknown-unknown
npm --prefix gui ci
npm --prefix gui run check
npm --prefix gui run bundle
```

生成物位于 `gui/dist/index.html`。具备相应平台的 Tauri 2 开发依赖后，可在 `gui` 中运行 `npm run tauri -- dev`。桌面命令调用原生 Rust 工作簿，浏览器调用同一工作簿协议的 Web Worker / WebAssembly 构建。网格由 Canvas 绘制可见区域，通用控件使用 Fluent UI React v9。

打开图形原型时会加载一张示例工作表。示例中把 `(3, 3)` 的值改为 130，`(7, 3)` 求和自动更新到 420，随后 `(7, 4)` 的平均值更新到 105。右侧检查器显示执行模式、上次触发来源、实际读取的格子和监听当前格的 Program。

响应式 Program 在启用时先执行一次，用运行期间实际读取的格子建立依赖。成功结果发生变化才触发下游。失败和循环保留上一次成功提交的结果及选区。响应式 Program 可以移动独立选择器，通过 `return` 更新结果。批量或跨格写入适用于手动 Program。工作簿保存和平台原生材质仍在后续范围。全窗编辑器使用 CodeMirror 6，支持 Virel 高亮、补全和带位置的错误标注。完整函数表及教程见 [Virel-Reference.md](docs/Virel-Reference.md)。

## 启动带接口的工作簿

发布包已包含 `gui/dist/index.html`。在包内 `lattice` 目录运行以下命令。示例使用 macOS 和 Linux 的 shell。

```sh
export LATTICE_API_TOKEN="$(openssl rand -hex 32)"
cargo run --release --locked -- serve 127.0.0.1:8787
```

打开 [工作簿](http://127.0.0.1:8787/)。浏览器与 API 连接到同一本正在运行的工作簿。示例的 `(7, 8)` 处理一条带 `amount` 的事件，调用 `(7, 9)` 的倍率 Program。在另一个终端设置和服务端相同的 `LATTICE_API_TOKEN`，然后发送请求。

```sh
curl -sS -X POST 'http://127.0.0.1:8787/api/v1/programs/7/8/runs' \
  -H "Authorization: Bearer $LATTICE_API_TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"amount": 23}'
```

用返回的 `id` 查询运行。下例用 `1` 表示第一次提交的编号。成功响应中的精确结果为 `"46"`，工作表 `(7, 8)` 也会显示 46。

```sh
curl -sS 'http://127.0.0.1:8787/api/v1/runs/1' \
  -H "Authorization: Bearer $LATTICE_API_TOKEN"
```

| 接口 | 用途 |
| --- | --- |
| `POST /api/v1/programs/{x}/{y}/runs` | 传入 JSON 并启动手动模式的 Program。返回 HTTP 202 和运行编号。 |
| `GET /api/v1/runs/{id}` | 查询某次执行的状态、等待目标、精确结果或错误。 |
| `GET /api/v1/cells/{x}/{y}` | 读取单元格的当前值。Program 在运行中或失败时仍保有上次成功值。 |

结果使用 `kind` 和 `value` 包装。精确数值以字符串表示，数组递归使用相同结构。运行状态是 `running`、`waiting`、`succeeded` 或 `failed`。同一 Program 正在运行时再次提交会返回 409。每次接受的 POST 会启动一次执行。API 最多保留最近完成的 128 次运行。

监听地址限于本机回环，API 使用 Bearer Token。跨设备部署时，可将 `/api/v1/` 经 HTTPS 反向代理转发到监听地址，并在上游请求中使用监听地址作为 `Host`。Tauri 桌面端运行同一宿主，设置 `LATTICE_API_TOKEN` 可在启动时启用 API，并可通过 `LATTICE_LISTEN` 设置监听地址。工作簿与运行历史保存在进程内存中，服务重启会加载示例工作簿。

## 命令行

在本目录运行以下命令。

```sh
cargo run --locked -- demo
cargo run --locked -- run examples/sum.virel 3 1 1,1=10.1 2,1=20 1,2=0.2 2,2=3
cargo test --locked
```

`demo` 将 Program 放在 `(3,1)`，对四格求和得到 `35`。第二次执行试图改写 `(1,1)` 与选择器，然后除以零。失败后，输入格仍为 `10`，Program 仍返回上次成功提交的 `35`，选择器仍覆盖原来的四格。

`run` 接收源码路径、Program 的横纵坐标以及若干 `X,Y=VALUE` 数值输入。例子输出精确值 `333/10`。语法或运行错误会附源码位置，并返回非零退出码。

## 原型范围

- 工作簿包含一张稀疏工作表。横纵坐标从 1 开始。矩形选区只存边界，非连续选区去重并按行优先遍历。
- 每个 Program 拥有独立的目标选择器，初始选中自身。`__selection__` 固定成员，读取时仍获取网格中的当前值。`__current__` 在选区有且仅有一格时返回 `Cell`，其余情况返回 `null`。
- 支持变量赋值、数组和下标、算术、比较、短路逻辑、`if`、`while`、`break`、`continue` 和 `return`。网格接口包括单格读写、矩形矩阵读写、选区集合运算和 Selector 修改。
- `math.sum`、`math.product`、`math.abs`、`math.min`、`math.max`、`math.pow`（整数指数）和 `math.factorial` 使用精确整数与有理数。十进制源码字面量按精确值解析。
- Program 可以手动或响应式运行。在一次执行中可以读取尚未提交的写入。执行成功后一次性提交写入、选择器和返回值。失败将保留上次成功结果。普通网格写入受 Program 单元格保护规则约束。
- 工作簿和事务都在内存中。文档保存、近似实数和复数属于后续开发范围。

`src/grid.rs` 实现工作簿、对象和提交，`src/language/` 实现 Virel 解析与执行，`tests/` 覆盖 Rust 内核、网格、对象和响应式调度。完成浏览器构建后，可用安装了 Playwright 和 Chromium 的 Python 环境运行 `python3 gui/tests/smoke.py`。执行 `cargo build --locked` 后可运行 `python3 gui/tests/hosted.py` 验证浏览器、运行时和 API。

## Virel 的函数、类和错误处理

可以在 Program 顶层声明函数和类。独立函数与对象方法都可以按参数数量重载。函数有独立的局部变量，可读取 Program 全局变量。类支持 `extends`、`init`、`this`、`super`、`public` 和 `private`。类实例及数组按值赋值，Cell 句柄保持网格对象的身份。

```text
func twice(value) { return 2 * value }

class Counter {
    private count = 0
    init(start) { this.count = start }
    func advance() { return this.count++ }
}

counter = new Counter(twice(10))
alias link counter
try {
    return alias.advance()
} catch (e) {
    return e.type
}
```

`alias link counter` 让别名跟随目标名称，给别名赋值也会写入目标。异常对象提供 `type`、`message`、`line` 和 `column`。语法错误在提交源码时报告，运行资源耗尽会终止本次执行。
