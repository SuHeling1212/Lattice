# Lattice

Lattice 是一个可在二维工作表中编写和运行 Virel 程序的工作簿。

- [项目说明与构建方法](lattice/README.md)
- [Virel 中文参考](lattice/docs/Virel-Reference.md)
- [Virel English quick guide](lattice/docs/Virel-Guide-en.md)

## 0.1 核心原型

- [架构与现状审计](docs/ARCHITECTURE.md)
- [实施路线及验收](docs/IMPLEMENTATION_ROADMAP.md)
- [SQLite 文件格式](docs/PERSISTENCE.md)

在仓库根目录构建并运行一个可重开的工作簿。用一个尚未存在的数据库路径。

```sh
cargo build --locked --manifest-path lattice/Cargo.toml
bin=./lattice/target/debug/lattice
printf 'return grid.cell(1,1).get() + grid.cell(2,1).get()\n' > sum.virel
"$bin" workbook new demo.lattice
"$bin" workbook sheet demo.lattice Inputs
"$bin" workbook set demo.lattice 1 1 1 10
"$bin" workbook set demo.lattice 1 2 1 20
"$bin" workbook program demo.lattice 1 3 1 auto sum.virel
"$bin" workbook get demo.lattice 1 3 1   # 30
"$bin" workbook set demo.lattice 1 1 1 30
"$bin" workbook get demo.lattice 1 3 1   # 50
```

每条命令都在独立进程中运行。前端构建产物与 CLI 数据文件通过各自的流程生成。
