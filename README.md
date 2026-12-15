# Fathom

Fathom 是一门顺序执行的通用编程语言。关键字用印度尼西亚语，类型只有数字、文本、
逻辑值、列表和空值，但内建了有向图和两种遍历。程序可以直接声明图，也可以声明
变量、写条件、循环、函数和递归，读取本地文本文件。

语言本体只有一个 C11 实现：`解释器/C语言版/fathom.c`。解释器由 C 编译器直接
编译成原生程序，运行时不借助其他语言的运行时，也没有包装脚本或转译步骤。

![图形浏览器](浏览器/截图/图形浏览器.png)

## 包里有什么

```text
Fathom/
├── README.md
├── LICENSE
├── Makefile
├── 文档/
│   ├── 语言入门.md          从第一个程序开始的教程
│   ├── 语法手册.md          词法、语法、语义、错误格式
│   ├── 浏览器使用.md        终端与图形浏览器的命令和选项
│   └── 界面语言fthui.md     界面描述语言 fthui
├── 解释器/
│   ├── README.md
│   ├── C语言版/
│   │   └── fathom.c         单文件 C11 解释器
│   └── 可执行/
│       └── fathomc          macOS arm64 原生可执行文件
├── 浏览器/
│   ├── README.md
│   ├── 源代码/              Rust 客户端，不含语言求值器
│   ├── 界面文档/            两份 .fthui 界面描述
│   ├── 截图/
│   └── 可执行/
│       └── fathom           macOS arm64 原生可执行文件
└── 示例/
    ├── keluarga.fth
    ├── sosial.fth
    ├── siklus.fth
    ├── berkas.fth
    └── berkas_data.txt
```

浏览器是独立的客户端，负责布局、输入和绘制。它运行源码时调用
`解释器/可执行/fathomc`，自己不解析、不求值 `.fth` 文件。因此整个包里只有一份
语言实现，语言也不依赖任何宿主运行时。

## 快速开始

命令都在包根目录执行：

```bash
./解释器/可执行/fathomc run 示例/keluarga.fth
./解释器/可执行/fathomc eval 'cetak "Halo, dunia!"'
./解释器/可执行/fathomc                    # 进入交互式会话
./浏览器/可执行/fathom                      # 终端浏览器
./浏览器/可执行/fathom browser              # 图形浏览器
```

重新编译：

```bash
make                # macOS：解释器和浏览器；其他平台：只编译解释器
make interpreter    # 只编译 C 解释器
make browser        # 只编译 Rust 浏览器
make test           # 自测与快速检查
```

完整的构建说明分别在 [`解释器/README.md`](解释器/README.md) 和
[`浏览器/README.md`](浏览器/README.md)。

## 语言示例

```fathom
graf keluarga {
  ibu -> budi
  ibu -> citra
  budi -> dewi
  citra -> eka
  dewi -> eka
}

cetak "anak dari ibu:"
jelajahi dari ibu kedalaman 1 {
  cetak simpul
}

cetak "rute dari ibu ke eka:"
jalur dari ibu ke eka {
  cetak jalur
}
```

输出：

```text
anak dari ibu:
ibu
budi
citra
rute dari ibu ke eka:
[ibu, budi, dewi, eka]
[ibu, citra, eka]
```

`jelajahi` 是按层遍历，`jalur` 枚举所有简单路径。图可以用 `dalam` 指定，节点可以
用字符串或裸标识符。完整的规则、作用域和错误文本在
[`文档/语法手册.md`](文档/语法手册.md)。

## 文档

| 文件 | 内容 |
|---|---|
| [`文档/语言入门.md`](文档/语言入门.md) | 十二章教程，每章有可运行的代码和输出 |
| [`文档/语法手册.md`](文档/语法手册.md) | EBNF、优先级、语义、内建函数、错误目录 |
| [`文档/浏览器使用.md`](文档/浏览器使用.md) | 两个浏览器的操作方式、选项和按键 |
| [`文档/界面语言fthui.md`](文档/界面语言fthui.md) | `.fthui` 界面描述语言 |
| [`解释器/README.md`](解释器/README.md) | 构建、REPL、HTTP 接口、自测 |
| [`浏览器/README.md`](浏览器/README.md) | 浏览器架构、源码分工、界面文档 |

## 实现

解释器用 C11 写成，一个文件，没有外部依赖。构建时只调用 `cc`。四个示例源码和
`berkas` 示例数据编译进二进制，所以把 `fathomc` 单独拷到别的目录也能用 `contoh`
命令。交互式会话、`run`、`eval`、`serve` 和内置自测都在同一个可执行文件里。

浏览器用 Rust 2021 写成，同样没有 Cargo 和第三方 crate，由 `rustc` 直接编译。
终端界面把文档布局成字符单元并用 ANSI 真彩色输出；图形界面把同一份文档布局成
像素矩形，自己写入 RGBA 帧缓冲，再用原生的 `NSWindow` 显示。矩形、圆角、线条和
像素混合由 `gfx.rs` 完成，只有字形交给系统的 CoreText 光栅化。界面描述使用独立的
fthui 语言，没有 HTML、CSS、JavaScript 或 WebView。
Rust 只出现在浏览器这个独立程序里，语言解释器的构建和运行都不需要它。

语言运行时有几处硬限制：循环每次最多执行 1,000,000 次，函数调用最多 256 层，
路径搜索最多 100,000 步，表达式和语句嵌套也有上限。错误统一写成
`Fathom error [line N]: ...`，退出码 1。这些限制和全部错误文本列在语法手册第 7 节。

## 平台

随包附带的两个可执行文件是 macOS arm64 的原生程序。C 解释器可以在任何有 C11
编译器和 POSIX socket 的系统上重新编译；浏览器目前依赖 macOS 的 AppKit、
CoreGraphics 和 CoreText，其他平台只能使用解释器部分。

## 许可

MIT。见 [`LICENSE`](LICENSE)。
