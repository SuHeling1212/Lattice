# 核心与前端接口

`Document` 创建和定位工作表，`Workbook` 负责表内操作。已有 `cell(x,y)`、`get`、`create_program`、`run` 和 `set_program_mode` 继续对 Rust 调用者开放。`set_many` 将多个普通值更新合并到一次提交与调度；Virel 的暂存写入复用同一个工作表执行和调度核心。

WASM Worker 与 Tauri 继续使用 JSON 请求。`set_many` 增量命令沿用现有视口、选中坐标和类型化输入，`edits` 每项为 `{cell:[x,y],kind,text}`。响应包括视口、选中格、结构化错误与自动运行事件。客户端可以用一次响应更新视图和日志。原生宿主尚用轮询追踪异步运行；待多表文件接入 UI 时，引入版本化通知和重同步策略，避免第二套计算逻辑。

SQLite 操作位于原生 API，取独立文件路径。CLI 可分别创建/保存与重开/继续计算，当前界面未连接 SQLite。

## 0.2 阶段 B 调度 API

- `set_many_deferred` 提交普通输入并合并调度原因；`set_many` 还会推进一个默认波次。
- `run_schedule_wave(limit, token)` 推进一个波次，返回状态、尝试次数与剩余任务。尝试可能推迟提交，`run_events()` 只记录这个波次的已完成、失败和取消事件。
- `pause_schedule`、`resume_schedule` 改变后续波次的控制状态。`drain_schedule(token)` 连续推进多个有界波次。
- `cancel_queued(cell)` 取消单个待运行任务；可在线程间传递的 `CancellationToken` 可协作中断正在执行的波次。
- GUI 响应可显示 `queued_programs` 和执行事件的 `cancelled`。主动续跑、暂停、取消与推送通知待 F 阶段接入桌面协议。

## 0.2 F：文档协议

视口请求保留 `selected`、`origin`、宽高字段，新增 `sheet_id`。响应返回 `revision`、当前工作表 ID、表目录和本文档的可见区域。同一波次的结果在 `events` 成批返回；依赖坐标带 `sheet_ids`。工作表创建、重命名、删除、复制、移动复用 Document 方法。

原生宿主提供有界通知通道，通知表示状态已变并要求读取最新视口，消费者接收不到每个中间修订也能重连。宿主生成、等待和结束 Program 时推进修订，运行取消单独报告。带窗口的前端丢弃已过期请求并重新取得最新状态。静态浏览器 Worker 与原生共享 Document 协议；可移植文件用 JSON 传送，桌面 SQLite 只在原生 Rust 读写。

工作簿桥接命令 `undo` 和 `redo` 沿用视口参数。响应中的 `can_undo` 和 `can_redo` 表示当前可用的历史操作。撤销会一并恢复批量修改、自动计算结果和依赖关系，并推进工作簿修订号。历史保留在当前打开的工作簿会话中，新的编辑会清空重做历史。原生宿主在有异步运行时通过 `history_locked` 暂时禁用历史操作。

`set_font_size` 的 `size` 接受 8–72 的整数像素值或 `null`。可选的 `areas` 使用 `[x1,y1,x2,y2]` 矩形数组，省略或为空时修改当前单元格。批量修改保留各单元格的颜色，并记录为一次撤销操作。响应的 `row_font_sizes` 返回当前视口每行已设置的最大字号，供网格计算自动行高。
