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

## 0.2 审计与决定

GitHub 默认分支 `main`，审计提交 `3d038e0`，工作区起始无未提交改动。站点第 16 版来自独立的站点源码提交 `9d76e41`，先于这一版的 SQLite 原型。

| 模块 | 源码现状 | 0.2 差距 |
|---|---|---|
| 调度 | `grid/workflow.rs` 捕获实际读取，维护反向边和失败重试边；局部队列在波次结束时丢弃 | 持久内存队列、独立的预算结果、暂停和取消 |
| 多表 | `document.rs` 管理稳定表 ID，每张表拥有独立网格和依赖图 | 作用域为文档的引用、统一的跨表调度和环检测 |
| 数值 | `lib.rs`、`language/evaluator.rs` 使用 BigRational，包含解析和运行资源预算 | 补千位数字、规范化和存档往返测试，确认哈希语义 |
| SQLite | `persistence.rs` 每次事务替换全部表快照；已有中断测试 | 先测替换单表、按格更新和日志三者的成本，再选迁移方案 |
| 通信 | `gui.rs` 为原生和 WASM 共用 JSON，`app.tsx` 轮询原生运行状态 | 带修订号的成批通知、重连视口同步 |
| 桌面 | `gui/src-tauri/src/main.rs` 启动演示宿主，有 Fluent 2 和现成编辑器 | 打开、保存、另存为和真实文档会话 |
| 构建 | 有 Rust、前端测试和基准，默认分支没有 GitHub Actions 工作流 | 用原生三平台 runner 验证，实际结果单独记录 |

B 阶段把易失队列放在原有网格，沿用现有 Virel 执行器和依赖索引。备选是让每个波次自动在宿主后台续跑；它会在尚无通知与取消协议时引入并发提交，所以将续跑权保留给调用者。C 阶段将以文档级 CellRef 设计跨表环境，再决定如何迁移队列所有权。
