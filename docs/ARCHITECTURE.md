# Lattice 0.1 架构与现状审计

审计基线为 GitHub 提交 `dda1f18`。源码分成 `lattice/src`、`lattice/gui`、`lattice/tests` 和语言文档。现有核心已能执行真实工作流，可以从它演进。

| 实际源码 | 已实现 | 差距 |
|---|---|---|
| `src/grid.rs`、`grid/input.rs` | 正整数坐标、稀疏值/样式/程序映射、选区、值转换、暂存写入 | 当前 Workbook 实际是一张表，文件级工作簿不存在 |
| `src/language`、`lib.rs`、`clock.rs` | 独立解析器、解释器、函数、类、异常、精确有理数、执行限制 | 仓库无 Virel 0.0.5 独立规范，兼容性只能对当前语言测试和手册验证 |
| `src/grid/workflow.rs` | 运行时捕获读集合、反向索引、局部调度、环检测、失败回退 | 外部改值只能逐格提交，手动程序没有统一的脏标记 |
| `src/host.rs`、`host/server.rs` | 原生异步任务、等待、HTTP、提交冲突检查 | 活跃任务只存在于内存，原生宿主只有单表 |
| `src/gui.rs`、`gui/engine.ts`、`gui/worker.js` | 同一 Rust 桥接用于 WASM 和 Tauri，前端读视口快照；浏览器每张表独立实例 | 核心没有多表文档命令，UI 周期读取状态，缺少批量命令 |
| `gui/grid.tsx`、`gui/virel-editor.tsx`、`gui/app.tsx` | Canvas 可见区绘制、Fluent 工具栏、CodeMirror、命令搜索 | 未测大工作簿视口帧率；命令搜索当前是手列清单；行列尺寸在 React 状态 |
| `Cargo.toml`、宿主和浏览器入口 | 原生与浏览器在内存中运行 | 没有 SQLite 连接、迁移、工作簿存档 |
| `tests/`、`gui/tests/` | 数值、工作流、选择器、桥接及浏览器回归 | 缺少真实数据库重开、批量合并和容量测量 |

保留 Rust、Fluent 2、二维坐标、Program 基本类型，以及运行时读取决定依赖的语义。Tauri、React 目前已有实现，仍是候选技术。Canvas 需补测。沿用已工作的 CodeMirror；只有明确发生编辑器能力缺口时，再单独比较 Monaco。

0.1 纵向原型从 Rust 文档 API 和原生命令行走通。现有 Web/Tauri 桥继续工作。SQLite 通过原生适配层接入，浏览器可继续编译现有核心。

其他设计见 [数据模型](DATA_MODEL.md)、[执行](EXECUTION_ENGINE.md)、[依赖](DEPENDENCY_ENGINE.md)、[持久化](PERSISTENCE.md)、[接口](API.md)、[路线图](IMPLEMENTATION_ROADMAP.md)。
