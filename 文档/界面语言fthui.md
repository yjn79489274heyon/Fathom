# fthui 界面语言

`fthui` 是 Fathom 的界面描述语言，跟 `.fth` 是两门语言。它只说明界面由哪些
部件组成、放在哪里、长什么样；没有表达式、条件、循环、函数，也不能执行任意
代码。动态数据由渲染器按 `peran`（角色）填进去。

- 文件扩展名：`.fthui`
- 编码：UTF-8
- 注释：`#` 到行尾
- 实现：`浏览器/源代码/ui_lang.rs`（词法、递归下降解析、校验）
- 默认文档：`浏览器/界面文档/终端界面.fthui`（终端）、`浏览器/界面文档/图形界面.fthui`（图形）

## 1. 词法

| 记号 | 形式 | 说明 |
|---|---|---|
| 标识符 | `[A-Za-z_][A-Za-z0-9_]*` | 节点 id、属性名、角色名、调色板名 |
| 字符串 | `"..."` | 支持 `\" \\ \n \t \r`；可跨行 |
| 数字 | `[0-9]+` | 非负整数 |
| 标点 | `{ } [ ] ( ) ,` | 结构、列表、函数式尺寸与位置 |
| 注释 | `# ...` | 直到行尾，可在任意记号之间出现 |

颜色一律写作 `rgb(r, g, b)`（每个分量 0..255），或引用 `palet` 中的名字，
因此 `#` 不会与颜色字面量冲突。

## 2. 语法

```text
dokumen  := palet? layar EOF
palet    := "palet" "{" (nama warna)* "}"
warna    := "rgb" "(" n "," n "," n ")"
layar    := "layar" id atribut* "{" isi* "}"
isi      := bilah | kisi
bilah    := "bilah" id atribut*
kisi     := "kisi" id atribut* "{" panel* "}"
panel    := "panel" id atribut*
atribut  := nama nilai
nilai    := string | angka | warna | daftar | ukuran | posisi
daftar   := "[" (string ("," string)*)? "]"
ukuran   := "tetap" "(" n ")" | "persen" "(" n ")" | "isi" "(" n ")"
posisi   := "(" n "," n ")"
```

`layar` 是唯一根。`bilah` 与 `panel` 是叶子；`kisi` 只包含 `panel`。
属性必须写在子块之前，否则报错。

## 3. 值

- **颜色**：`rgb(4, 18, 28)` 或调色板名。调色板必须在根之前声明。
- **字符串列表**：`["jalankan", "contoh"]`，用于 `tombol`、`keping`、
  `petunjuk`、`bantuan`。
- **轨道列表**：`[persen(31), isi(1), persen(31)]`
  - `tetap(n)`：固定单元（终端）或像素（图形）
  - `persen(n)`：可用空间的百分比，0..100
  - `isi(n)`：按权重分配剩余空间，n > 0
- **位置**：`pada (kolom, baris)`，1 基，列在前。

## 4. 属性

| 属性 | 类型 | 适用 | 含义 |
|---|---|---|---|
| `peran` | 标识符 | 全部 | 语义角色 |
| `judul` | 字符串 | `layar`/`bilah`/`panel` | 标题 |
| `glif` | 字符串 | `bilah`/`panel` | 标题前缀符号 |
| `aksi` | 字符串 | `bilah`/`panel` | 标题右侧动作提示，渲染为 `[aksi]` |
| `subjudul` | 字符串 | `bilah` | 顶栏副标题 |
| `alamat` | 字符串 | `bilah` | 地址前缀，渲染器接当前文件名 |
| `tombol` | 字符串列表 | `bilah` | 工具栏按钮 |
| `keping` | 字符串列表 | `panel` | 语法 chip |
| `petunjuk` | 字符串列表 | `panel` | 快速示例行 |
| `bantuan` | 字符串列表 | `layar` | 帮助浮层逐行文本 |
| `latar` | 颜色 | 全部 | 背景 |
| `tinta` | 颜色 | 全部 | 文字 |
| `lebar` / `tinggi` | 数字 | 根/`bilah` | 设计尺寸或固定高度 |
| `tepi` | 数字 | 根 | 面板区外边距（图形） |
| `kolom` / `baris` / `celah` | 轨道列表/数字 | `kisi` | 轨道与间距 |
| `pada` | 位置 | `kisi` 的子节点 | 网格位置 |
| `rentangbaris` / `rentangkolkolom` | 数字 | 子节点 | 跨行/跨列 |

## 5. 角色

| 角色 | 允许类型 | 渲染内容 |
|---|---|---|
| `judul` | `bilah` | 品牌、副标题、地址栏 |
| `berkas` | `bilah` | 当前文件、示例序号、统计 |
| `alamat` | `bilah` | 地址栏与快捷键提示 |
| `alat` | `bilah` | 工具栏（按钮来自 `tombol`） |
| `masukan` | `bilah` | 输入行与光标 |
| `status` | `bilah` | 状态点、状态、文件/视图、上一条命令 |
| `katalog` | `panel` | 示例、图列表、图例 |
| `sumber` | `panel` | 带行号源码 |
| `catatan` | `panel` | 输出/错误 |
| `peta` | `panel` | 边或节点集合 |
| `sintaks` | `panel` | 关键字 chip 与示例 |

角色全局唯一（空角色除外），且必须与节点类型匹配。

## 6. 布局

- 根的子节点按声明顺序纵向排列；`bilah` 用 `tinggi` 固定高度，
  `kisi` 占据剩余空间。
- `kisi` 按 `kolom`/`baris` 解析轨道，轨道间留 `celah`。
- 子节点用 `pada` 放到网格；省略时按行优先自动流式放置。
- `rentangbaris`/`rentangkolkolom` 跨越多条轨道。
- 终端以字符单元为单位，图形浏览器以像素为单位；同一份文档在两种目标下
  的百分比/权重语义一致。

## 7. 校验与错误

解析完成后、渲染之前执行：

1. 有且只有一个 `layar` 根；
2. `layar` 只含 `bilah` 与一张 `kisi`；
3. `kisi` 只含 `panel`；`bilah`/`panel` 不得有子节点；
4. `pada` 从 1 开始，不超出父级轨道与跨度；
5. id 全局唯一；
6. `peran` 与类型匹配且不重复；
7. 颜色引用存在于 `palet`；
8. `persen(n)` 在 0..100，`tetap`/`isi` 的 n > 0。

错误格式：

```text
Fathom ui error [line N]: pesan
```

读取失败（文件不存在等）没有行号：

```text
Fathom ui error: tidak dapat membaca 'x.fthui': ...
```

## 8. 工具

```bash
./浏览器/可执行/fathom ui --check                 # 校验内置终端文档
./浏览器/可执行/fathom ui --check --ui X.fthui    # 校验任意文档
./浏览器/可执行/fathom ui --summary               # 打印调色板、节点树、轨道、角色
./浏览器/可执行/fathom ui --dump --ui X.fthui     # 渲染一帧
./浏览器/可执行/fathom render --ui X.fthui --out frame.ppm
```

优先级：`--ui` > `FATHOM_UI` > 当前目录或可执行文件旁的 `界面文档/*.fthui` > 编译进二进制的副本。

## 9. 示例

```fthui
palet {
  dasar rgb(4, 18, 28)
  panel rgb(7, 30, 44)
  tinta rgb(232, 247, 241)
  aksen rgb(242, 166, 90)
}

layar layar judul "Contoh" lebar 80 tinggi 24 latar dasar tinta tinta {
  bilah kepala peran judul glif "◆" judul "CONTOH" tinggi 1
  kisi isi kolom [persen(30), isi(1)] baris [isi(1)] celah 1 {
    panel kiri peran katalog judul "KATALOG" latar panel pada (1, 1)
    panel kanan peran sumber judul "SUMBER" latar panel pada (2, 1)
  }
  bilah status peran status judul "contoh" tinggi 1
}
```

新增属性或角色时，要同时修改 `浏览器/源代码/ui_lang.rs`、两份默认文档和本文件。
