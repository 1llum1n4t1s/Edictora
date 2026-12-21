<p align="center">
  <img src="icon/app_icon.png" alt="Edictora 图标" width="128">
</p>

# Edictora

[English](README.md) | [日本語](README.ja.md) | 简体中文 | [繁體中文](README.zh-TW.md) | [한국어](README.ko.md) | [Español](README.es.md) | [Français](README.fr.md) | [Deutsch](README.de.md) | [Português (Brasil)](README.pt-BR.md)

**一款 Windows 工具，可根据保存在各扩展程序仓库中的源文件，批量读取、比较并更新您的 Chrome Web Store 和 Firefox 附加组件（AMO）商品详情（说明和 URL 等）。**（Firefox 附加组件使用 `edictora amo`，不使用 Chrome，直接调用 AMO API v5。）

公开的 Chrome Web Store（CWS）API（v2）无法读取或写入商品详情，Chrome 也不允许扩展程序操作 CWS 页面。
因此 Edictora 通过 Chrome DevTools Protocol（CDP）驱动使用专用配置文件的 Chrome 实例，并以与真人相同的输入方式编辑开发者信息中心。
它是一个单一的命令行工具（`edictora.exe`），使用 Rust 编写，不需要 .NET 或 Node.js 等运行时。

> [!IMPORTANT]
> Edictora 依赖开发者信息中心的页面布局。它是在信息中心以**日语**显示的情况下验证的。
> 英语信息中心也能识别，但英语的界面标签尚未在真实屏幕上验证。
> 如果 Edictora 找不到某个字段或按钮（例如信息中心改版之后），它会在不做任何更改的情况下停止。

## 功能

- **pull**：从信息中心读取当前值（说明、官方 URL、主页 URL 和支持 URL）。只读。
- **diff**：显示与源文件的差异。只读，也是默认命令。
- **push**：仅重写有差异的字段，并**保存为草稿**，然后重新加载页面，将保存的值与源文件进行核对。
- **图片**：如果配置中的项目写了 `images`，`pull`、`diff`、`push` 也会处理商店图片（商店图标、截图、小型宣传图块、宣传横幅）。可用 `--only text|images|privacy|distribution` 和 `--image-scope all|global|localized` 缩小范围。
- **“隐私”标签页**：如果配置中的项目写了 `privacy`，`pull`、`diff`、`push` 也会处理控制台的“隐私”标签页（Privacy practices：单一用途说明、各权限的理由、数据使用披露）。可用 `--only privacy` 缩小范围。只保存为草稿，不会提交审核。
- **submit**：将一个项目提交审核。不会更改“审核后自动发布”设置。
- **create**：从软件包（ZIP）创建 CWS 新内容（草稿）（需要 `--package` 和 `--yes`，见[创建新内容](#创建新内容create)）。
- **amo**：不打开 Chrome，通过 AMO API v5 对 Firefox 附加组件的商品详情执行 `amo pull` / `amo diff` / `amo push`，并用 `amo create` 新建附加组件（写入需要恰好一个 `--item` 和 `--yes`）。
- **api**：不打开 Chrome，直接调用 Chrome Web Store API（上传、发布、状态、统计等；写入操作需要 `--yes`）。
- **login**：使用专用配置文件打开 Chrome，让您自行登录 Google。
- **update**：如有新版本，则下载并安装。通过 Setup 安装 Edictora 时，还会在您登录 Windows 时自动运行；Portable 版可以用 `current\edictora.exe update` 手动更新。

## 显示语言

Edictora 的消息、差异输出和帮助文本提供九种语言：日语、英语、简体中文、繁体中文、韩语、西班牙语、法语、德语和巴西葡萄牙语。

- 默认情况下，Edictora 按以下顺序决定语言：环境变量 `EDICTORA_LANGUAGE`，然后是 `LC_ALL`、`LC_MESSAGES` 和 `LANG`（空值、`C` 和 `POSIX` 会被跳过），最后是 Windows 显示语言。如果都没有给出受支持的语言，则使用英语。
- 要明确指定语言，请将 `EDICTORA_LANGUAGE` 设置为 `ja`、`en`、`zh-CN`、`zh-TW`、`ko`、`es`、`fr`、`de` 或 `pt-BR` 之一。旧名称 `EDICTORA_LANG` 仍会被读取，但 `EDICTORA_LANGUAGE` 优先。
- `edictora mcp` 无论显示语言是什么，始终以英语回答，因为它的工具说明和响应是由 AI 代理读取的。
- 这与开发者信息中心的语言（日语或英语）以及您商品详情的 `locales` 无关。
- 日志文件供作者排查问题使用，因此其中的固定消息保持为日语。日志中包含的错误消息则遵循显示语言。

## 安装与更新

运行 `Edictora-win-Setup.exe`（Velopack 安装程序）。它无需管理员权限，会安装到 `%LOCALAPPDATA%\Edictora`。

- 安装后，`edictora` 可在任何新打开的命令提示符或 PowerShell 窗口中使用，因为 Setup 会把 `%LOCALAPPDATA%\Edictora\current` 添加到您的用户 `Path`。
- 当您登录 Windows 时，`edictora-updater.exe` 会在无窗口状态下运行。如果 `https://edictora.kagayoi.com` 上有更新的版本，它会下载该版本，检查其大小和哈希值，然后进行安装。
  - 它以 `Edictora Updater` 为名注册在 HKCU 的 `Run` 下，因此您可以在任务管理器的“启动应用”中将其关闭。
  - 结果会写入日志。
- 要手动更新，请运行 `edictora update`。它会向标准错误输出报告；当您已是最新版本或更新已开始时以退出码 0 退出，失败时以退出码 1 退出。在 `edictora` 退出后，Update.exe 会替换文件。
- Portable 版（`Edictora-win-Portable.zip`）不会在登录时自动更新，也不会把自己添加到 `Path`。要更新它，请在您解压的文件夹中运行 `current\edictora.exe update`。从源代码构建的可执行文件不会自行更新。
- 当 `login`、`pull`、`diff`、`push` 或 `submit` 正在运行时，绝不会应用更新。Edictora 会先完成下载，稍后再应用更新。
  - 如果在应用更新期间运行这些命令之一，它会在不打开 Chrome 的情况下以退出码 1 退出。请稍候，然后重新运行。
  - 更新进程退出后，在 Update.exe 完成文件替换之前，这些命令同样会停止。
- 卸载会移除 `%LOCALAPPDATA%\Edictora` 以及 `Run` 和 `Path` 条目。您的数据（`%LOCALAPPDATA%\Edictora.Data`）和设置（`%APPDATA%\Edictora`）会被保留，如果不再需要，请自行删除。

## 系统要求

- Windows 10 或 Windows 11（x86_64）
- Google Chrome。Edictora 会自动查找它，您也可以在配置文件中设置 `chromePath`，或传入 `--chrome`。
- CWS 开发者账号
- 如果从源代码构建，需要 Rust（在 `rust-toolchain.toml` 中固定）。只有在修改页面内脚本时才需要 Bun。

## 使用方法

### 1. 编写配置文件

默认位置是 `%APPDATA%\Edictora\config.json`；您可以用 `--config` 更改。
对于每个项目，将每个语言区域映射到它的源文件。**您省略的字段绝不会被读取、比较或写入。**

```jsonc
{
  // Optional. Defaults to %LOCALAPPDATA%\Edictora.Data\chrome-profile
  "profileDir": "%LOCALAPPDATA%\\Edictora.Data\\chrome-profile",
  // 可选。管理 CWS 项目的 Google 账号邮箱（用 authuser 打开控制台；账号不同则停止）
  "googleAccount": "you@example.com",
  "items": [
    {
      "itemId": "abcdefghijklmnopabcdefghijklmnop",   // 32-character CWS item ID
      "name": "Replace Translator",                     // Optional (for display)
      "baseDir": "D:\\Dev\\ReplaceTranslator",          // Optional (base for relative paths; defaults to the config file's folder)
      "locales": {
        "en": {
          "description": {
            "file": "webstore/store-listing.en.txt",
            "sectionStart": "^■ Description",           // Start after this heading line
            "sectionEnd": "^■ Category"                 // Stop before this heading line
          },
          "homepageUrl": "https://example.com/",
          "supportUrl": "https://example.com/support"
        }
      }
    }
  ]
}
```

- 如果只给出 `description.file`，则整个文件都会用作说明。
- 提取区段时，Edictora 取起始标题之后、结束标题之前的行。它会去除首尾的空行和行尾空白，并将换行符统一为 `\n`。如果找不到标题，则报错停止。
- 没有键的 URL 字段会被忽略。`""` 表示该字段应为空。但**主页 URL（`homepageUrl`）是提交审核的必填项**：为空时 CWS 不允许提交，`submit` 会以专用错误停止，`push` / `diff` 在其未设置或为空时给出警告。
- 未知的键（例如拼写错误）会报错。允许使用注释和尾随逗号。

#### 类别（可选）

在项目中添加 `category`，即可读取、比较并保存商店的类别（信息中心的“类别”字段，所有语言共用）。请写小写的键。与其他字段一样，**不写就不会改动类别**。

```jsonc
"category": "productivity"    // one of the keys below; leave it out to skip the category
```

- 键：`productivity`, `communication`, `tools`, `developer_tools`, `workflow_and_planning`, `education`, `lifestyle`, `art_and_design`, `entertainment`, `games`, `shopping`, `social_networking`, `news_and_weather`, `well_being`, `household`, `travel`, `just_for_fun`, `make_chrome_yours`, `privacy_and_security`, `accessibility`, `functionality_and_ui`。未知的键属于配置错误（退出代码 2）。“未选择类别”不能作为源值。
- 类别由所有语言共用，因此每个项目只读写一次（而不是每种语言一次）。它包含在 `--only text` 中，`--locale` 不会缩小其范围。`push --yes` 仅在有差异时才改写，保存为草稿，重新加载后再次核对。
- 项目可以只有 `category` 而没有 `locales`（仅管理类别）。
- 仅在信息中心以日语显示时可用（英语界面的文案尚未验证）。

#### 语言（没有 `_locales` 的内容，可选）

软件包中没有 `_locales` 时，商品详情的语言在信息中心的“语言”字段中指定。在项目中写入 `language`（`ja`、`en`、`en_US` 形式的选项值），即可读取、比较并保存为草稿。**不写就不会改动。**

```jsonc
"language": "ja"
```

- 属于 `--only text`，不受 `--locale` 筛选。写 `locales` 时，只能写与 `language` 相同的一种语言（`en_US` 对应 `en-US`）。
- `push` 会先设置语言，再写商品详情。带 `_locales` 的内容不能指定（不写任何内容并停止）。
- 仅在信息中心以日语显示时修改。

#### 公开设置（可选）

在项目中写入 `visibility`（`public` 或 `unlisted`），即可读取、比较“分发”标签页的公开设置并保存为草稿。**不写就不会改动。** 不处理价格和分发地区。不能指定 `private`（退出码 2）。可用 `--only distribution` 缩小范围。仅在信息中心以日语显示时可用。

#### 商店图片（可选）

在项目中添加 `images` 即可管理商店图片。与其他字段一样，**没有写的键不会被触碰**。路径相对于 `baseDir`。

```jsonc
"images": {
  "icon": "icons/icon-128.png",                             // 128x128 (a transparent PNG is allowed)
  "smallTile": "webstore/images/tile-small.png",            // 440x280
  "marquee": "webstore/images/tile-marquee.png",            // 1400x560
  "globalScreenshots": { "dir": "webstore/images/en" },     // or { "files": ["a.png", "b.png"] }
  "localizedScreenshots": {                                 // zh_CN = zh-CN
    "ja": { "dir": "webstore/images/ja" },
    "zh_CN": { "dir": "webstore/images/zh_CN" }
  }
}
```

- `dir` 按文件名升序使用文件夹直下的 `screenshot-*.png`（1–5 张）。`files` 按书写顺序使用（1–5 张）。
- 仅支持 PNG：24 位、无 Alpha，截图为 1280x800 或 640x400，小型图块为 440x280，横幅为 1400x560。Edictora 会在打开 Chrome 之前检查这些规格以及同一组内是否有重复图片（退出码 2）。但商店图标（`icon`）是例外：必须是 128x128，可以是带透明的 PNG（8 位 RGB 或 RGBA）。比较时包含 Alpha，完全透明的像素的颜色会被忽略。它由所有语言共用，所以 `--image-scope global` 包含它。
- 项目可以只写 `images` 而不写 `locales`（仅图片）。
- **图片按解码后的像素比较，而不是按文件字节。** 控制台会重新编码上传的 PNG，所以保存的文件字节与原文件不同，但像素相同。Edictora 会下载控制台上的每张图片（`=s0` 原图，仅通过 HTTPS 访问 `*.googleusercontent.com`，不带 Cookie），并按顺序比较像素哈希。无法下载或解码的图片结果为“无法比较”，既不视为一致，也不会替换。
- `push --yes` 只在有差异时整体替换一个位置（先全部删除，再按顺序上传），然后保存草稿、重新载入并再次核对。处理顺序为：商店图标 → 小型图块 → 横幅 → 全语言截图 → 各语言的本地化截图。
- **删除图片会立即在控制台生效**（会提示“此操作无法撤销”，且未保存就重新载入后该位置仍为空）。如果 push 中途停止，草稿中可能缺少图片：再次运行即可补全。待审核的项目不会被触碰。
- 只有一种语言的项目没有本地化截图，请使用 `--image-scope global`。如果 `localizedScreenshots` 中的语言不在控制台上，Edictora 会在更改任何内容之前停止：请使用 `--image-scope global` 或 `--locale`。
- 如果 Edictora 无法确认切换语言后页面内容已随之切换（例如说明文字和本地化截图都与上一种语言相同），它会不写入任何内容并停止（退出代码 4）。如果在保存后重新读取页面时无法确认切换，已保存的内容会保留，但不会报告成功，而是以错误结束（退出代码 1）。
- 仅当控制台以日语显示时才能写入图片（英文文案尚未确认）。

```powershell
edictora diff --only images --item <id>                                  # Images only (read-only)
edictora push --only images --image-scope global --item <id> --yes      # Replace global images, save as draft, verify
```

#### “隐私”标签页（可选）

为扩展程序添加权限后，必须在控制台的**“隐私”标签页**（Privacy practices）中填写权限理由等内容，才能提交审核。在项目中添加 `privacy`，即可从源文件读取、比较并以草稿保存这些字段。与其他字段一样，**没有写的键不会被触碰**。

```jsonc
"privacy": {
  // Text fields use the same "file + sectionStart / sectionEnd" as `description`
  "singlePurpose": { "file": "webstore/store-listing.txt", "sectionStart": "^■ Single purpose$", "sectionEnd": "^■ Data usage$" },
  "permissions": {                                  // manifest permission name -> justification; host permissions use the special key "host"
    "activeTab": { "file": "webstore/store-listing.txt", "sectionStart": "^  activeTab:$", "sectionEnd": "^  scripting:$" },
    "host": { "file": "webstore/store-listing.txt", "sectionStart": "^  Host permissions:$", "sectionEnd": "^■ Privacy policy URL$" }
  },
  "dataUsage": {
    "collected": ["personallyIdentifiable", "authentication"],   // the kinds to check; the rest are unchecked
    "certify": true                                            // checks the three declarations; only true is allowed
  },
  "policyUrl": "https://example.com/privacy"            // absolute http(s) URL; "" means the field should be empty
}
```

- 正文与 `description` 一样，从文件中截取区段（见上文）。会去掉开头的空行，并去掉所有行共有的缩进，因此缩进写在 `  activeTab:` 下面的理由也可以直接使用。每段正文不能为空，且不超过 1,000 个字符；Edictora 会在打开 Chrome 之前检查（退出码 2）。
- `collected` 可写 `personallyIdentifiable`、`health`、`financial`、`authentication`、`personalCommunications`、`location`、`webHistory`、`userActivity`、`websiteContent`（只勾选写出的，其余取消勾选）。`certify` 只能为 `true`（表示勾选“不出售”等三项声明）；`false` 或省略都会报配置错误。
- **权限列表本身也会核对。** 写了 `permissions` 时，配置中有而控制台上没有的权限（或相反）会显示在比较结果中，`push` 会在写入任何内容之前停止：请在配置中补上，或修正 manifest。
- `policyUrl` 是隐私权政策网址字段：http(s) 绝对 URL（最多 2,048 个字符），或表示应为空的 `""`。不写则不会改动。它与此标签页的其他字段一起保存为草稿。
- `remoteCode`（`{ "uses": false }`，或 `{ "uses": true, "justification": {...} }`）可以写在配置中，但控制台上对应的字段尚未在实际界面中确认，因此写了之后 `diff` 会报告错误，`push` 会停止。目前请不要写。
- 仅当控制台以日语显示时可用（英文文案尚未确认）。只保存为草稿，Edictora 绝不会提交审核。
- 项目可以只写 `privacy` 而不写 `locales` 和 `images`（仅“隐私”标签页）。

```powershell
edictora diff --only privacy --item <id>          # Privacy practices tab only (read-only)
edictora push --only privacy --item <id> --yes    # Rewrite differing fields, save as draft, reload and verify
```

### 2. 登录

```powershell
edictora login
```

Chrome 会使用专用配置文件打开。请在其中登录 Google 并打开开发者信息中心。
- 一旦 Edictora 看到信息中心，就会把登录状态保存在配置文件中并退出。
- 默认最多等待 10 分钟。可用 `--wait <minutes>` 设置为 1–120 分钟。
- Edictora 绝不会处理您的密码或验证码；这些都由您自己输入。

#### 创建新内容（`create`）

```powershell
edictora create --package build\extension.zip --yes
```

- 上传 Manifest V3 软件包（ZIP）创建草稿内容，并显示新 ID 和后续步骤（在 `items[]` 中写入 `itemId` → `push` → `submit`）。不会改写配置文件。不能使用 `--item`、`--locale`、`--only`。
- **草稿无法删除，也无法撤销。** 列表中已有同名内容或达到上限时，不创建任何内容并以退出码 4 停止。
- 退出码 6 表示传递文件后无法确认是否已创建。**请勿重新执行 `create`**，在信息中心的列表中确认，如有草稿，将其 ID 写入 `items[]`。
- 仅在信息中心以日语显示时可用。无法通过 MCP 使用。

### 3. 比较与更新

```powershell
edictora diff                                   # Show differences for all items (read-only)
edictora pull --item <id>                       # Show current values (read-only)
edictora push --item <id> --locale en           # Show differences and stop (no --yes, so nothing is written)
edictora push --item <id> --locale en --yes     # Rewrite differing fields, save as draft, verify
edictora submit --item <id> --yes               # Submit one item for review
```

| 退出码 | 含义 |
|---|---|
| 0 | 成功（无差异） |
| 1 | 运行时错误（信息中心操作失败、验证不一致、同一 Chrome 配置文件正被另一个 edictora 使用等） |
| 2 | 参数或配置无效，或 `api` 的 `CWS_*`、`amo` 的 `AMO_JWT_*` 环境变量缺失或无效（不会打开 Chrome） |
| 3 | 发现差异（`diff`，或未带 `--yes` 的 `push`） |
| 4 | 写入已中止（审核中，或无法确定状态；`amo` 中表示不是已启用且状态为已公开、待审核或未完成的扩展程序，请用 `amo diff` 确认；`amo create` 中表示已存在相同 GUID；`create` 中表示已有同名内容或达到上限） |
| 5 | 需要登录（自动等待登录未完成，或工作途中登录已过期；再次运行时，如有需要会打开登录窗口） |
| 6 | 结果未知或可能只部分生效（`api`、`amo` 的写入和 `create`；重试前先用 `api status` / `amo diff` / 信息中心的列表确认） |
| 130 | 已中断（Ctrl+C） |

进度输出到标准错误，结果输出到标准输出。

`pull`、`diff`、`push` 和 `submit` 在无窗口（无头）状态下运行 Chrome，因此 Chrome 绝不会跳到您的工作窗口前面。
如果想观看运行过程，请添加 `--show-browser`。`login` 始终显示窗口，因为需要您手动操作。 如果 Google 登录已过期，`pull`、`diff`、`push` 和 `submit` 会自行打开带窗口的 Chrome，等待您完成登录（最长 10 分钟），然后关闭窗口并继续。登录未完成（超时、窗口被关闭，或同一配置文件下仍有无窗口的 Chrome 导致无法显示窗口），或工作途中登录过期（此时不会打开窗口，请再次运行）时，会以退出代码 5 停止。

> [!WARNING]
> `--show-browser` 供人观看屏幕时使用。通过 AI 代理或脚本运行 Edictora 时请勿使用：Chrome 窗口会弹出到用户的屏幕上，而且 AI 本来也看不到它。
> 要查明失败原因，请使用错误消息和失败时保存的页面文本快照。
> - 错误消息包含覆盖元素、元素的边界以及视口大小。
> - 页面快照（按行列出每个可见元素的角色、名称、值、状态和位置的文本文件）保存到 `%LOCALAPPDATA%\Edictora.Data\diagnostics`，错误消息会显示路径。当 `pull` 或 `diff` 读取信息中心失败时，也会保存快照。Edictora 不会截取屏幕截图。

#### Chrome Web Store API（`api`）

上传、发布、状态和统计通过 `api` 完成：它不打开 Chrome，也不使用 `config.json`，而是直接调用 Chrome Web Store API（v2）。

```powershell
edictora api status --item <id>                                       # 查看状态（只读）
edictora api upload-and-publish --item <id> --zip ext.zip --yes       # 上传 ZIP 并提交审核
edictora api rollback --item <id> --new-version 1.2.4 --reason "..." --validate-only   # 仅验证（不需要 --yes）
```

| action | 说明 |
|---|---|
| `status` / `reviews` / `rating-summary` / `metrics` | 获取状态、评价、评分汇总、统计（只读） |
| `upload` | 将 ZIP 上传为草稿（`--zip`；需要 `--yes`） |
| `publish` | 将草稿提交审核（`--staged` `--deploy-percentage` `--skip-review` `--block-on-warnings`；需要 `--yes`） |
| `upload-and-publish` | 上传，仅在确认上传完成后提交审核（需要 `--yes`） |
| `cancel-submission` | 取消待审核的申请（需要 `--yes`） |
| `deploy-percentage` | 提高分阶段发布的比例（`--percent`；需要 `--yes`） |
| `rollback` | 将旧版本作为新版本不经审核重新发布给所有用户（`--new-version` `--reason`；需要 `--yes`，`--validate-only` 则不需要。请先验证） |

- 认证使用环境变量 `CWS_CLIENT_ID`、`CWS_CLIENT_SECRET`、`CWS_REFRESH_TOKEN`（OAuth refresh token；不支持 service account）和 `CWS_PUBLISHER_ID`。缺失或无效时，会在发出任何请求之前以退出码 2 停止，并且只显示变量名。无法更改连接目标。`CWS_PUBLISHER_ID` 必须是实际的 publisherId（不能用 `me`，至少 8 个字符）。
- CWS 返回的 JSON 输出到标准输出，摘要和建议输出到标准错误。机密值不会出现在输出和日志中。
- 退出码 6 表示发出写入请求后结果未知，或可能只部分生效（包括上传仍在处理或无法确认完成，以及上传后发布失败）。重新上传或重试之前，请先用 `edictora api status --item <id>` 确认。
- 尚未用真实的 Chrome Web Store API 验证过。

### 4. 从 AI 代理使用（MCP）

`edictora mcp` 是通过标准输入输出运行的 MCP 服务器。把它注册到 Claude Code、Codex 或其他客户端后，AI 在编辑您的商品详情时就能找到并使用 Edictora。

**如果 Claude Code 和 Codex 的官方 CLI（`claude` 和 `codex`）在 `PATH` 中，Setup 会自动把 Edictora 注册到这两者。** 它只查找 `claude.exe` 和 `codex.exe`，不使用 `.cmd` 包装器（例如通过 npm 安装时）；如果只有 `.cmd`，请按下面的步骤手动注册。卸载时只会移除指向 Edictora 的注册。
- 如果安装时缺少某个 CLI，或注册没有及时完成，Edictora 会在您下次登录时重试。之后才安装 CLI 的情况也一样。
- 如果您在注册添加之后自行移除了它，Edictora 不会再次添加。

对于 Portable 版，或这两者之外的客户端（例如 Claude Desktop 或网关），请使用下面的某种方法注册一次。
请以绝对路径给出已安装的 exe：
- Setup 版：`%LOCALAPPDATA%\Edictora\current\edictora.exe`。自动更新替换文件时，此路径保持不变。
- Portable 版：您解压的文件夹中的 `current\edictora.exe`。

使用 `PATH` 中的 `edictora` 也可以，但在安装之前启动的客户端看不到新的 `PATH`，所以使用绝对路径更稳妥。

**Claude Code**（适用于所有项目）

```powershell
claude mcp add --scope user edictora -- "$env:LOCALAPPDATA\Edictora\current\edictora.exe" mcp
```

**Codex**

```powershell
codex mcp add edictora -- "$env:LOCALAPPDATA\Edictora\current\edictora.exe" mcp
```

或者把它添加到 `%USERPROFILE%\.codex\config.toml`（请替换 `<username>`）：

```toml
[mcp_servers.edictora]
command = 'C:\Users\<username>\AppData\Local\Edictora\current\edictora.exe'
args = ["mcp"]
```

**Claude Desktop 以及其他使用 JSON 文件配置的客户端**（请替换 `<username>`）：

```json
{
  "mcpServers": {
    "edictora": {
      "command": "C:\\Users\\<username>\\AppData\\Local\\Edictora\\current\\edictora.exe",
      "args": ["mcp"]
    }
  }
}
```

如果您使用 MCP 网关（例如 Toolport），请在网关上注册相同的命令（stdio，参数为 `mcp`）。会打开 Chrome 的工具需要数分钟，请延长网关单次调用的超时时间（Toolport 的话，在 `registry.json` 的 `edictora` 服务器上设置 `requestTimeoutMs`，例如 `1800000`）。若上限为 30 秒，`edictora_diff` 和 `edictora_push` 会被中途切断。

**Toolport 与自动注册（Setup 版）**
- 此判断在任何操作系统上都会进行（Windows、macOS、Linux）；Setup 本身目前只提供 Windows 版。
- 对 Claude Code 和 Codex 分别判断：同时满足以下两点时，Setup 会跳过 `claude mcp add` / `codex mcp add`。(1) 该客户端的设置中有 Toolport 网关（`~/.claude.json` 的 `mcpServers`，或 `~/.codex/config.toml`）。(2) Toolport 的 registry（`%APPDATA%\Toolport\registry.json`；位置可通过 `TOOLPORT_REGISTRY` / `TOOLPORT_DATA_DIR` 更改）中有一个已启用的服务器，以 `mcp` 参数启动 `edictora.exe`，并且位于正在使用的配置文件中。若与 Setup 所注册的是同一实体，则记录原因 `toolport`；若是另一个实体，则记录 `toolport-foreign`，两种情况下 Setup 都会跳过直接注册。无法判断时，仍按以往方式直接注册。此判断在 Windows、macOS 和 Linux 上进行（registry 的默认位置：Windows 为 `%APPDATA%\Toolport\registry.json`，macOS 为 `~/Library/Application Support/Toolport/registry.json`，Linux 为 `$XDG_CONFIG_HOME/Toolport/registry.json`（为绝对路径时；否则为 `~/.config/Toolport/registry.json`））；在其他系统上不做此判断，直接注册。
- 已有的注册不会被移除。跳过之后，如果您从该客户端移除了 Toolport 网关，或 Toolport 所指向的可执行文件已不存在，Edictora 会在下次更新或下次登录时（登录时运行的更新用 exe）添加直接注册。如果您在 Toolport 中停用或删除了 Edictora，则不会添加。Setup 已直接注册过一次的客户端，即使您自行移除，也不会被自动重新添加（只会补回 Setup 跳过的客户端）。
- 如果之后才添加 Toolport，并且只想移除直接注册，请运行 `claude mcp remove edictora --scope user` 或 `codex mcp remove edictora`。
- 如果 Toolport 提供的是另一个实体的 `edictora.exe`（不是 Setup 所注册的那个），Setup 同样会跳过直接注册，记录原因 `toolport-foreign`，并在 `%LOCALAPPDATA%\Edictora.Data\logs\Edictora_yyyy-MM-dd.log` 中写入警告。要修复，请把 Toolport 中 `edictora` 服务器的 command 改为指向 Setup 版的可执行文件（`%LOCALAPPDATA%\Edictora\current\edictora.exe`）。请勿把可执行文件复制到其他位置（副本不会被更新）。每次 Setup、更新和登录时都会重新判断：Toolport 改为指向 Setup 版后，记录会变为 `toolport`；Toolport 所指向的可执行文件不存在时，则直接注册。
- 不检查 Toolport 的工具隔离（更新使工具发生变化时会被隔离的功能）。
- 可以通过 `%APPDATA%\Edictora\config.json` 中的 `mcpRegistration` 选择行为：`auto`（默认；上述行为）、`direct`（始终直接注册）、`off`（不自动注册或修复；卸载时仍会移除指向 Edictora 的注册）。安装程序只读取默认的配置路径，不读取用 `--config` 指定的配置。其他命令会把这三个值以外的值报告为配置错误。安装程序把无效值或不是有效 JSON 的配置文件当作 `auto` 处理，并记入日志。

| 工具 | 功能 |
|---|---|
| `edictora_list_items` | 显示配置文件涵盖的内容（项目、语言区域、源文件）。不会打开浏览器。 |
| `edictora_diff` | 显示与源文件的差异（只读） |
| `edictora_pull` | 显示当前值（只读） |
| `edictora_push` | 重写有差异的字段并保存为草稿。未带 `confirm: true` 时，只显示差异并停止（试运行）。 |
| `edictora_submit` | 将一个项目提交审核。必须提供 `item` 和 `confirm: true`。 |
| `edictora_amo_*`（3 个） | Firefox 附加组件（AMO）的商品详情：`edictora_amo_pull`、`edictora_amo_diff`（只读）、`edictora_amo_push`（必须提供 `item` 和 `confirm: true`）。认证用的 `AMO_JWT_ISSUER` / `AMO_JWT_SECRET` 需设置在 MCP 服务器的 env 中 |
| `edictora_api_*`（10 个） | Chrome Web Store API：`status` `upload` `publish` `upload_and_publish` `cancel_submission` `deploy_percentage` `rollback` `reviews` `rating_summary` `metrics`。6 个写入工具必须提供 `confirm: true`（`rollback` 在 `validateOnly: true` 时不需要）。 |

- 工具共 18 个（商品详情 5 个、`edictora_amo_*` 3 个、`edictora_api_*` 10 个）。
- API 工具从 MCP 服务器的 env 读取环境变量 `CWS_*`。Setup 直接注册到 Claude Code 和 Codex 时不会设置 env，因此那样注册后 API 工具会以退出码 2 结束。请把 `CWS_*` 加到 Toolport 等注册项的 env 中。

- 这些工具运行与 CLI 相同的代码，具有相同的保护措施和退出码。每个结果都以退出码及其含义开头。发现差异（3）不被视为错误。
- 客户端无法选择显示浏览器（`--show-browser`）、运行 `login`，也无法设置配置文件或 chrome.exe。除下面所说的登录窗口外，Chrome 始终在无窗口状态下运行。
- 如果您的登录已过期，Edictora 会在您的屏幕上打开登录用的 Chrome，等待您完成登录（最长 10 分钟），然后继续执行工具调用。若登录未完成，工具会请您在终端中运行 `edictora login`。
- 调用按顺序逐个运行。您可以用 `notifications/cancelled` 取消正在运行的调用。
- 对所有项目执行 `diff` 可能需要几分钟，因此请给您的客户端设置较宽裕的超时时间。

## Firefox 附加组件（AMO）

`edictora amo pull|diff|push [--item <addon>]... [--locale <代码>]... [--config <文件>]` 通过 AMO API v5 管理 addons.mozilla.org 上 Firefox 附加组件的商品详情。不使用 Chrome、专用配置文件和登录。配置写在同一个 `config.json` 的 `amoAddons[]` 中（独立于 `items[]`；未写的字段不会被触碰，空字符串视为错误）。

```jsonc
{
  "amoAddons": [{
    "addon": "my-addon",              // slug、GUID 或数字 id
    "baseDir": "D:\\Dev\\MyExtension",
    "locales": { "en-US": {
      "name": "My Addon", "summary": "Does one thing well.",
      "description": { "file": "store/en.md", "sectionStart": "^# Description", "sectionEnd": "^# " },
      "homepage": "https://example.com/", "supportUrl": "https://example.com/support",
      "supportEmail": "support@example.com", "privacyPolicy": { "file": "PRIVACY.md" }
    }},
    "categories": ["bookmarks"], "tags": ["notes"],
    "screenshots": [{ "file": "shots/1.png", "caption": { "en-US": "Main view" } }],
    "icon": "icons/icon-128.png"
  }]
}
```

- `name` 和 `summary` 可以写字符串，也可以写与 `description` 相同的 `file` / `sectionStart` / `sectionEnd` 对象。`description` 和 `privacyPolicy` 按纯文本处理：Markdown 符号会转义后发送，从而按原样显示；被 AMO 变成链接的 URL 仍判定为一致。
- 认证使用环境变量 `AMO_JWT_ISSUER` 和 `AMO_JWT_SECRET`（AMO 的 API 密钥）。端点不可更改。缺失或无效时，在发送任何请求之前以退出代码 2 停止。JWT 每个请求生成一次，获取图片时不会附带。
- `pull` 和 `diff` 只显示。`diff` 有差异时退出代码为 3，有无法比较的字段（例如以其他尺寸提供的图标）时为 1。
- `push` 必须恰好指定 1 个 `--item` 并加上 `--yes`，总是先读取并比较，且只写入状态为已公开、待审核或未完成且未被停用的扩展程序（否则退出代码 4）。顺序：各字段 → 隐私政策 → 屏幕截图（创建 → 排序 → 删除多余的）→ 图标，写入后重新读取确认。**写入 AMO 可能不经审核而立即公开。**
- 退出代码 6（结果未知或仅部分生效）时，请先用 `edictora amo diff` 确认再重试。写入不会自动重试。
- `amo create --item <guid> --package <文件> --license <slug> [--source <压缩包>] --yes` 会新建上架（listed）的附加组件（同时把首个版本提交审核），然后像 `push` 一样写入商品详情。`addon` 为该 GUID 的配置项需要 `categories`，以及 AMO 将用作默认语言的那种语言（`manifest.json` 的 `default_locale`；未指定或 AMO 不提供该语言时为 `en-US`）的 `name` 和 `summary`（两者都要有）；软件包的 `manifest.json` 中的 `browser_specific_settings.gecko.id` 必须相同。打包或压缩混淆过的代码 AMO 要求提供源代码，用 `--source`（`.zip`、`.tar.gz`、`.tgz`、`.tar.bz2`）附加。GUID 已存在时以退出代码 4 停止；退出代码为 6 时请先用 `edictora amo pull` 确认。
- 尚未在真实的 AMO API 上验证（例如删除预览图、图片主机、图标缩放，以及整个 `amo create`）。

## 保护措施

- 默认情况下 Edictora 只显示差异，不做任何更改。只有 `push --yes` 才会写入，只有 `submit --item <id> --yes` 才会提交审核。
- 保存草稿和提交审核是互相独立的操作。提交一次只处理一个项目；没有批量提交。
- 保存之前，Edictora 会检查每个重写的字段是否与源文件完全一致。保存之后，它会重新加载页面并再次检查。如果有任何不一致，就不保存，或者报错停止。
- 对每个语言区域，Edictora 依次切换语言、重写字段、验证、保存，然后重新加载并再次验证。如果某个语言区域失败，该项目其余的部分会被跳过。
  - 不会跨语言区域回滚：失败之前已保存的语言区域会作为草稿保留。
  - 在您将项目提交审核之前，不会有任何内容公开。
- 当无法确认项目状态可以安全编辑时（例如“审核中”），Edictora 不会写入。它绝不会取消审核。
- 字段和按钮通过标签、角色和文本查找，绝不使用 CSS 类名。如果一次查找没有恰好匹配一个元素，Edictora 就会停止。
- Chrome 不带自动化标志启动，并会被正常关闭。**配置文件绝不会被删除。**
- 同一个 Chrome 配置文件一次只供一个 edictora（CLI 或 MCP 工具）使用。如果另一个 edictora 正在使用它，后运行的命令会在不打开 Chrome 的情况下以退出代码 1 停止。在保存、删除或上传图片以及提交审核之前，Edictora 会再次确认标签页仍停留在该项目的页面上。
- 失败时保存的页面文本快照保存到 `%LOCALAPPDATA%\Edictora.Data\diagnostics`，绝不会保存到您的仓库中。其中可能包含信息中心页面上字段的值（publisherId 以及 Google 账号的姓名和电子邮件地址会被遮盖）。
- 图片更新只替换有差异的位置。不会调整顺序，更不可能提交审核（图片处理中没有调用提交的途径）。
- “隐私”标签页的更新只改动有差异的字段，不会提交审核（代码中没有可调用的途径）；如果控制台上的权限与配置不一致，会在写入任何内容之前停止。

- `api` 的写入操作（上传、发布、取消、发布比例、rollback）只有在明确指定 `--yes`（MCP 为 `confirm: true`）时才会执行（`rollback --validate-only` 仅验证，不需要）。上面的“绝不会取消审核”针对的是 `push` 对商店信息的写入；取消待审核的申请只能通过明确指定 `api cancel-submission --yes` 来完成。
- 发出 `api` 写入请求后结果未知时，会以退出码 6 停止，不会自动重试。在用 `api status` 确认之前，请勿重新上传。

## 文件存放位置

| 内容 | 位置 |
|---|---|
| 配置文件（源文件映射） | `%APPDATA%\Edictora\config.json` |
| Chrome 配置文件（包含您的登录状态） | `%LOCALAPPDATA%\Edictora.Data\chrome-profile` |
| 日志（包括更新结果） | `%LOCALAPPDATA%\Edictora.Data\logs` |
| 失败时的页面文本快照 | `%LOCALAPPDATA%\Edictora.Data\diagnostics` |
| 应用本身（通过 Setup 安装时） | `%LOCALAPPDATA%\Edictora`（卸载时整体移除） |

数据保存在 `Edictora.Data` 中，与应用分开，这样卸载时就不会同时删除您已登录的 Chrome 配置文件。旧位置的数据（例如 `%LOCALAPPDATA%\Edictora\chrome-profile`）不会自动迁移。

Chrome 配置文件包含您的登录 Cookie。请勿分享它，不再需要时请自行删除。
发布者 ID（信息中心 URL 的一部分）在日志中会被遮蔽。

### 找不到配置文件时（Claude 桌面应用）

Claude 桌面应用是打包（MSIX）应用。从它内部启动的程序在 `%APPDATA%` 或 `%LOCALAPPDATA%` 下创建**新**文件夹时，Windows 会把它放进应用专用存储（`%LOCALAPPDATA%\Packages\<包>\LocalCache\...`），而不是真实位置，普通终端看不到。当配置或 Chrome 配置文件是从这样的位置读取时，Edictora 会在标准错误输出警告；配置不存在时会列出在那里找到的副本。解决办法是将该文件（文件夹）移到消息中显示的真实位置，例如 `%APPDATA%\Edictora\config.json`。Edictora 不会自动读取或移动这些副本。

## 构建

主程序使用 Rust 编写（`crates/edictora/`）。

```powershell
cargo build --release          # target\release\edictora.exe and edictora-updater.exe (Bun not needed)
cargo test
cargo fmt --check
cargo clippy --all-targets -- -D warnings
```

在信息中心页面内运行的脚本位于 `page-scripts/`（Bun + TypeScript）。生成的 `page-scripts/dist/edictora.js` 会嵌入 exe 中，因此只有在修改这些脚本时才需要 Bun。

```powershell
cd page-scripts
bun install --frozen-lockfile   # install dependencies (TypeScript only)
bun run typecheck      # type-check
bun run build          # regenerate dist/edictora.js
bun run check          # check that dist/edictora.js is up to date
bun test               # run the page-script tests (fake DOM)
```

**`sectionStart` / `sectionEnd` 中的正则表达式**：Edictora 使用 Rust 的 `regex` crate，因此不支持先行断言、后行断言（`(?=…)`、`(?!…)`、`(?<=…)`、`(?<!…)`）和反向引用（`\1`）；它们会在加载配置时导致错误。像 `^■ Description` 这样的普通模式可以照常使用。

测试时，您可以覆盖：
- 本地数据根目录，用 `EDICTORA_LOCAL_ROOT`（默认 `%LOCALAPPDATA%\Edictora.Data`）
- 漫游根目录，用 `EDICTORA_ROAMING_ROOT`（默认 `%APPDATA%\Edictora`）
- 更新源，用 `EDICTORA_UPDATE_URL`（默认 `https://edictora.kagayoi.com`；明文 `http://` 仅允许用于 `127.0.0.1`）

Velopack 包同时包含 `edictora.exe`（主 exe）和 `edictora-updater.exe`。
- 更新不使用 velopack crate：Edictora 自己通过 WinHTTP（Windows 内置的 HTTP API）获取源、下载并验证包。
- 安装、替换文件和卸载交给 Velopack 的 Setup.exe 和 Update.exe。

## 分发

发布版本由 Cloudflare R2 在 `https://edictora.kagayoi.com` 提供（Velopack 渠道 `win`）。发布流程请参阅 [docs/release.md](docs/release.md)。

## 许可证

请参阅 [LICENSE](LICENSE)。隐私方面请参阅 [PRIVACY_POLICY.md](PRIVACY_POLICY.md)。
