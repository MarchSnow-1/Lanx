# AGENTS.md

本文件为人类开发者 / Coding Agent 所写，用于规范化本项目开发过程中的一些细节

Written for human developers and coding agents, to lay out the details of how this project is developed

## 0. 先看什么 / Read first

1. README.md : 项目说明与使用文档
2. docs/**/*.md : 代码的详细介绍文档
3. 涉及哪个模块的工作，先读对应模块源文件开头的注释

本项目每个源文件开头均说明了其编写原因，请不要凭猜测推断代码意图，也不要随意进行破坏性修改

1. README.md : project description and usage documentation
2. docs/**/*.md : detailed documentation of the code
3. Before working on a module, read the comments at the top of that module's source files

Every source file in this project explains at its top why it was written; do not guess at code intent, and do not make destructive changes casually

## 1. 依赖引入 / Dependencies

第三方依赖的处理原则：**适当采用成熟依赖替代自行实现**

自行实现容易在边界条件上出错，而这类错误往往只在特定输入下才会暴露
成熟库的使用者众多，常见问题在大部分情况下都已被发现并修正

引入依赖前应确认：

- 它消除的是**容易出错**的代码，还是仅减少了几行工作量？
- 它会引入多少传递依赖，体积与供应链风险是否可接受？
- 项目是否仍在维护，许可证是否允许当前用法？

简单来说：**依赖并非不可引入，但不应随意引入，引入前需权衡利弊**

Third-party dependencies: **prefer a mature dependency over a hand-rolled implementation**

Hand-rolled code tends to get edge cases wrong, and those errors often only surface under specific input
A mature library has many users, so common problems have in most cases already been found and fixed

Before adding a dependency, also confirm:

- Does it eliminate **error-prone** code, or merely save a few lines?
- How many transitive dependencies does it pull in, and are the size and supply-chain risk acceptable?
- Is the project still maintained, and does its licence permit the intended use?

In short: **a dependency is not forbidden, but it must not be added casually; weigh the trade-offs first**

## 2. 提交信息 / Commit messages

提交信息用英文写，遵循[约定式提交](https://www.conventionalcommits.org/)：格式 `<type>(<scope>): <description>`，只写一行，简洁地说明这次改了什么

不写多行小作文，提交信息只需要简单概括提交内容的一行文本
提交信息的作用是让人知道"这一步做了什么"，而"为什么这么做"则应当写在代码注释里

常用 type：`feat` `fix` `refactor` `perf` `docs` `test` `build` `ci` `chore` `style`

```
feat(update): use the Semver library for version comparison
docs: document the .dev/ convention in AGENTS.md
```

Write commit messages in English, following [Conventional Commits](https://www.conventionalcommits.org/): format `<type>(<scope>): <description>`, a single line that concisely states what this change does

Do not write multi-line essays; a commit message only needs one line summarising the change
Its job is to tell people "what this step did"; "why it was done" belongs in code comments

Common types: `feat` `fix` `refactor` `perf` `docs` `test` `build` `ci` `chore` `style`


## 3. 测试数据与示例值 / Test data and fixtures

**代码与测试数据应该使用规范、清晰易懂的通用名称进行命名**

- 示例值一律用 `example` / `Example` / `EXAMPLE` / `examples` 这类**通用占位**，例如用户名用 `example`，域名用 `example.com`，仓库用 `username/repository`
- **不得**使用真实域名、仓库名、用户名、设备序列号或使用任何机器上的绝对路径来编写代码 / 测试用例 / 注释，也不得使用**由它们截取或变体而来的名字**

**Code and test data must be named with standard, clear, generic terms**

- Fixtures use generic placeholders such as `example` / `Example` / `EXAMPLE` / `examples` — for instance `example` for a user name, `example.com` for a domain and `username/repository` for a repository
- Do **not** write a real domain, repository name, user name or device serial into code, test cases or comments, and do not use an absolute path from any machine — nor a name **derived or abbreviated** from any of them

## 4. 文档约定 / Documentation conventions

If you are a contributor, you can use AI to assist in writing documentation

- 文档按读者分层：`docs/guide/` 为用户文档，`docs/architecture/` 为架构与设计文档；文档目录不与代码目录逐一镜像
- 文档只记录代码里看不出来的东西：设计意图、模块边界、并发与锁不变量、状态机与取舍等内容，不复述代码字面逻辑、字段清单或调用顺序
- 多语言按结构与语义同步，各语种的章节结构与语义保持一致，修改任一语种后必须同步其余语种，只改一边视为未完成
- 文档内的跨文档引用带语言后缀：中文文档指向 `_zh-Hans.md`，英文文档指向 `_en-US.md`，不同语种应指向各自后缀

- Documentation is layered by audience: `docs/guide/` holds user documentation and `docs/architecture/` holds architecture and design documents; the document layout does not mirror the code layout directory by directory
- Documents record only what the code alone does not show: design intent, module boundaries, concurrency and locking invariants, state machines, and trade-offs; do not restate literal code logic, field lists, or call sequences
- Language versions stay in sync by structure and meaning, with matching section structure and meaning across languages; after editing one language, update the others in the same change, and a one-sided edit counts as unfinished
- Cross-document references carry the language suffix: Chinese documents point at `_zh-Hans.md`, English documents at `_en-US.md`, and other languages point at their own suffix

## 5. 针对 Agent 的协作方式建议 / Agents rules

This section is intended for the agent, it is written exclusively in Chinese to ensure maintainability and conciseness.

### 5.1 修改与提交

- 分批修改：对用户下定的任务进行拆分并进行多次小幅度修改，避免一个 commit 中提交大量代码
- 小步提交：除明确要求及特殊情况外，让每次 commit 具有清晰易懂的英文约定式提交 commit 消息，便于后续维护
- 未经允许不推送：推送分支、打 tag 与发布 Release 由用户决定，不要在未明确授权的情况下擅自推送或打 tag，也不要擅自修改 git 配置中的作者等内容

### 5.2 沟通与透明

- 行为透明：在思考与分析或是连续执行任务期间告知用户你正在执行的内容，工作完成后报告已完成事项、验证结果、遗留风险
- 先说明再修改：阐明目标与影响范围；涉及高风险范围或可能导致严重后果时先给出方案，不要擅自执行
- 高准确性：存在不确定的问题时先进行确认，不要猜测用户意图

### 5.3 注释与文案

- 简洁易懂：尽量使用简短、通俗易懂的语言风格来编写注释，以降低后期维护成本
- 维护注释：全部代码注释需保持中英双语并遵循本规则；若变更代码内容需同步排查并更新对应注释；修改或追加注释时保持连续的整段中文加连续的整段英文结构，不得把新增注释穿插到另一语种段落之后
- 注释原则：自文档化优先，注释解释「为什么（Why）」而非「是什么（What）」；代码本身已经说明执行逻辑，注释只说明业务背景、边界条件、并发与锁约束、权衡取舍、外部依赖限制或反直觉设计的原因
- 禁止无关上下文：注释中不得出现任何与代码无关的外部上下文（如日期、真机实测/抓包/日志分析过程、`.dev/` 路径、issue/PR 编号、开发批次号等）；描述外部依赖行为时直接陈述客观事实（如「客户端延迟处理该指令，此处对齐节奏」），不写排查经过
- 版本号：不在注释里写死临时或阶段性版本号（如 `v0.1.0`），版本号会随发布演进而注释里的旧版本号不会自动更新，表述范围时去掉版本号字样即可
- 断言边界：注释、文案与说明中不要使用「永久」「永远」「绝不」「一定会」这类无限定范围的断言，也不得把当前观察到的情况说成普遍规律；改为写清边界：在什么条件下、哪个函数走哪条分支、因此出现什么结果；业务概念词如「永久禁言」「永久有效」「永久领取键」按业务含义使用，不属于无限定范围的断言

### 5.4 格式与多语言

- 注释语言结构：注释须写成连续的整段中文 + 连续的整段英文，不得中英逐行交替；修改或追加注释时在所属语种段落内增删，不得把新增注释穿插到另一语种段落后面
- 保持格式：注释不要在句尾添加句号，除非一行有两个句子需要区分；也不要在行尾添加没有必要的句号；如需编写多行注释，保证一句话在一行注释内写完，严禁一句话分多行来写
- 多语言：修改日志等面向用户的内容必须同步更新全部 i18n 文件并进行验证

### 5.5 文件与禁止事项

- 临时文件一律放 `.dev/`，此目录已被本仓库 gitignore 忽略，用于存放临时文件；一切不应被 git 追踪的文件均应该放置在此目录，如临时排查脚本、测试用配置等
- 出现在仓库内的任何内容不应引用来自临时目录的文件/内容
- 严禁修改 AGENTS.md 文件，维护者明确指示时除外