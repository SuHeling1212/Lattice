# 核心与前端接口

`Document` 创建和定位工作表，`Workbook` 负责表内操作。已有 `cell(x,y)`、`get`、`create_program`、`run` 和 `set_program_mode` 继续对 Rust 调用者开放。`set_many` 将多个普通值更新合并到一次提交与调度；Virel 的暂存写入复用同一个工作表执行和调度核心。

WASM Worker 与 Tauri 继续使用 JSON 请求。`set_many` 增量命令沿用现有视口、选中坐标和类型化输入，`edits` 每项为 `{cell:[x,y],kind,text}`。响应包括视口、选中格、结构化错误与自动运行事件。客户端可以用一次响应更新视图和日志。原生宿主尚用轮询追踪异步运行；待多表文件接入 UI 时，引入版本化通知和重同步策略，避免第二套计算逻辑。

SQLite 操作位于原生 API，取独立文件路径。CLI 可分别创建/保存与重开/继续计算，当前界面未连接 SQLite。
