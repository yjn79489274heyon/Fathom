# Fathom 解释器

解释器只有一个 C 源文件：`C语言版/fathom.c`。词法、递归下降语法分析、求值、图遍历、
文件读取、交互式会话和 HTTP 服务都在这一个文件里。运行时不调用 Python、Node、
Java，也不做转译；源码由 `cc` 直接编译成原生可执行文件。

```text
解释器/
├── C语言版/
│   └── fathom.c          解释器源码（C11，约 4900 行）
├── 可执行/
│   └── fathomc           macOS arm64 可执行文件
└── README.md
```

## 构建

需要 C11 编译器和 POSIX socket。macOS、Linux 和 BSD 都可以用：

```bash
cc -std=c11 -O2 -Wall -Wextra -Werror -pedantic \
  -o 解释器/可执行/fathomc 解释器/C语言版/fathom.c
```

包根目录的 `Makefile` 也封装了这条命令：

```bash
make             # 构建解释器和浏览器
make interpreter # 只构建解释器
make test        # 自测和几个冒烟检查
```

`-Werror` 是有意加上的：源码在开启全部警告时应当零警告。换编译器时如果遇到
不同版本的警告，可以去掉 `-Werror` 再看具体信息。

## 运行

```bash
./解释器/可执行/fathomc                    # 交互式会话
./解释器/可执行/fathomc run 示例/keluarga.fth
./解释器/可执行/fathomc eval 'cetak 1 + 2'
./解释器/可执行/fathomc run -              # 从标准输入读源码并运行
./解释器/可执行/fathomc --graphs           # 从标准输入读源码，输出图 JSON
./解释器/可执行/fathomc serve 8120         # HTTP 接口
./解释器/可执行/fathomc --self-test        # 内置自测
./解释器/可执行/fathomc --help
```

`run -` 和 `--graphs` 是给浏览器用的稳定接口。前者只运行一段完整源码，不猜测
是不是会话命令；后者只执行顶层的 `graf` 声明并输出 JSON，供浏览器的图面板使用。

### 交互式会话

不带参数启动时，标准输入是终端就进入交互式会话。输入一行或多行源码，括号和花括号
配平后自动执行；不配平时提示 `...>` 继续输入。变量、函数和图在会话期间一直保留，
`reset` 清空。

常用命令：

| 命令 | 作用 |
|---|---|
| `bantuan` | 显示帮助 |
| `contoh [1..4]` | 列出或载入内置示例 |
| `jalankan [文件]` | 运行当前输入，或在全新会话里运行文件 |
| `muat 文件` | 把文件读进输入缓冲，不运行 |
| `simpan 文件` | 把当前缓冲写入文件 |
| `bersihkan` / `batal` | 清空当前输入缓冲 |
| `reset` | 清空变量、函数、图和缓冲 |
| `status` | 显示会话状态 |
| `keluar` | 退出 |

命令前可以加冒号，例如 `:keluar`。管道输入如果以命令开头（或行首有冒号），按
命令脚本处理；否则当作一整段源码运行。

### 内置示例

四个示例的源码都编译进二进制，离开包目录也能使用：

```text
contoh 1   keluarga   图声明、BFS、路径
contoh 2   sosial     函数、递归、过滤、路径
contoh 3   siklus     环、简单路径、邻居查询
contoh 4   berkas     读取文本文件（数据由程序在临时目录生成）
```

## HTTP 接口

```bash
./解释器/可执行/fathomc serve 8120
```

| 方法与路径 | 响应 |
|---|---|
| `GET /` | 纯文本提示 |
| `GET /api/health` | `ok` |
| `GET /api/ui` | 解释器摘要文本，响应头 `X-Frontend: fathom-c` |
| `POST /api/run` | 请求体为源码；成功时响应体是程序输出，`X-Lang-Status: ok` |
| `POST /api/graph` | 请求体为源码；返回图 JSON，字段 `ok`、`graphs`、`name`、`nodes`、`edges` |

语言错误仍返回 HTTP 200，响应头 `X-Lang-Status: error`，响应体是带行号的错误
文本。未知路径返回 404，畸形请求返回 400。服务只监听 `127.0.0.1`，没有 TLS、
鉴权和 keep-alive，适合本机使用。

## 自测

```bash
./解释器/可执行/fathomc --self-test
```

自测在二进制内部运行 37 项检查，覆盖图遍历、函数与递归、作用域、类型规则、数字
格式、错误路径、会话状态保持、文件读取和表达式深度上限。全部通过时输出
`37 lulus, 0 gagal` 并返回 0。

## 实现要点

- **一个文件**：读源码、解析、求值、遍历、会话和 HTTP 都在 `fathom.c` 里，按注释
  分区；没有外部库。
- **内存**：AST、字符串和列表主要放在 bump arena 里，程序结束时统一释放。
- **值**：数字是 `double`，文本是 UTF-8，列表不可变；相等比较和显示都递归处理
  列表。
- **错误**：统一格式 `Fathom error [line N]: ...`，写标准错误，退出码 1。解析器
  和求值器都带递归深度上限，不会因为恶意输入栈溢出。
- **图**：节点按首次出现顺序建立索引，邻接表去重；BFS 用队列，路径枚举用显式栈。
- **宿主环境**：运行只依赖 libc 和系统 socket。仓库里没有 `.py`、`.js`、`.sh`
  包装层，也没有把源码转成别的语言再执行。

语法和语义见 [`../文档/语法手册.md`](../文档/语法手册.md)，入门教程见
[`../文档/语言入门.md`](../文档/语言入门.md)。
