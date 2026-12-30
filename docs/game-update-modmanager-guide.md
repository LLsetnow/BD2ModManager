# 游戏版本更新后的 BD2ModManager 维护指南

先完成 `F:\Neowiz\Brown-Dust-2-Asset` 的更新，再开始本指南。资产仓库负责资源解包、归档、配表、SHA-256 清单和发布。BD2ModManager 以资产仓库已经确认的版本为输入，维护「约会互动」和「皮肤映射」的目录、内嵌数据及游戏插件兼容性。

## 1. 确认输入版本

1. 在 Manager 的「设置 → 常规 → 目录」中确认游戏目录指向本次要支持的安装。以独立 PC 版为例，选择含有 `BrownDust II.exe` 的 `F:\Neowiz\Browndust2\BrownDust2_10000002`。
2. 记录游戏版本、客户端渠道、资产仓库提交、`catalogVersion` 和当前 Manager 版本。`catalog-manifest.json` 的 `gameVersion` 应与目标游戏版本一致，`characters.json` 和 `modmanager.json` 应通过清单中的 SHA-256 校验。
3. 确认「美术素材库目录」指向包含清单、目录 JSON 和 `audio/dating` 的素材库根目录。Manager 的目录同步会向配置的素材库目录写入已发布的数据。若要保持资产仓库的 Git 工作区干净，用素材库副本或发布镜像接收下载。
4. 优先用本次资产仓库的更新记录或与上一版的差异，列出新增、改动和退役的约会场景及服装。以实际表中的 ID 和资源地址核对。

| 资产仓库文件 | Manager 侧用途 |
| --- | --- |
| `catalog-manifest.json` | 按游戏版本同步目录，读取文件路径和 SHA-256。 |
| `characters.json` | `dating` 提供约会场景到服装的对应关系，`characters` 提供名称、头像、服装归属和造型类型。 |
| `modmanager.json` | `dating.legacyNativeSceneIds` 用于旧设置迁移，`dating.fallbackScenes` 提供互动插件的本地回退场景。 |
| `audio/dating/illust_datingN.json`、`audio/dating/index.json` | 检查 P 入口的场景配置、交互和音频索引。 |
| `index.json` 和当期资产更新记录 | 核对服装别名、资源路径、背景、约会 Lobby 和 Interaction 的对应关系。固定皮肤映射表随皮肤插件发布。 |

## 2. 更新约会互动

1. 启动或重启 Manager，使运行时目录同步完成。`characters.json` 优先使用素材库内通过清单校验的文件，其次使用已缓存目录，最后使用内嵌目录。若页面还是旧数据，检查素材库路径、清单的游戏版本、文件哈希和下载记录。
2. 核对每个待上线的场景在 `characters.json` 的 `dating` 对象中都有场景编号到服装 ID 的对应项，且该服装出现在 `characters` 数组，有可用的 `assets.character_image`。自 `4.3.6` 起，`load_characters` 也会自动用服装行上的 `dating_id` 回填顶层 `dating` 缺失项，但资产仓库仍建议保持 `dating` 与 `dating_id` 一致。
3. 打开「约会互动」，确认新增或更新的场景可见、头像和名称正确、场景状态为就绪。P 入口测试场景加载、交互点、姿势切换、音频和 Reset。原生入口独立测试列表、进入场景和交互，并用当期资产记录核对有效 Lobby 行及其 Interaction ID。
4. 已保存的场景开关按 `sceneId` 保留。若游戏改了场景的服装 ID、头像地址或其他已写入 `settings.json` 的字段，检查旧设置是否仍引用旧值，必要时按场景 ID 迁移受影响的字段，并保留 P / 原生开关及个人参数。
5. 若本次要更新 Manager 的离线回退，把已确认的资产仓库 `characters.json` 和 `modmanager.json` 同步到 Manager 的 `src-tauri/data/`。若要更新互动插件的独立回退，同时更新插件仓库中的 `plugins/BD2PreviewInteractions/data/modmanager.json`。

入口代码见 [约会互动后端](../src-tauri/src/interactions.rs) 和 [互动插件说明](https://github.com/LLsetnow/BrownDustPlugin/blob/main/plugins/BD2PreviewInteractions/README.md)。

## 3. 更新皮肤映射

1. 发布资产仓库的 `characters.json` 并确认 Manager 已完成目录同步。皮肤页用运行时目录显示来源服装和目标造型。
2. 根据当期资产的服装关系，核对每一对来源服装和目标造型的 `costume_id`、`character_id`、`skin_type` 及实际立绘、背景、技能资源。用官方关系确认来源与目标，保留六位编号的前导零。同一对映射只出现一次，目标造型也不能同时作为另一条映射的来源。
3. 需要新增或调整皮肤映射时，在插件仓库更新 `plugins/BD2CostumeSkins/data/costume-skins-default.json`，核对 `mappings` 和 `selectedSkins` 是否一致。该文件也会嵌入 `BD2CostumeSkins.dll`。官方映射随皮肤发布包提供。安装新版 DLL 后，Manager 同步映射到 `BepInEx/plugins/BD2CostumeSkins/settings.json`，同时保留现有用户的总开关、单项启停与已选皮肤。
4. 在「皮肤映射」中检查新增造型已自动出现在列表中，能够启停、切换并在重开后保持选择。游戏内验证切到目标、切回原版、停用映射时的立绘、背景和技能表现。

入口代码见 [皮肤映射后端](../src-tauri/src/skins.rs) 和 [皮肤插件说明](https://github.com/LLsetnow/BrownDustPlugin/blob/main/plugins/BD2CostumeSkins/README.md)。

## 4. 检查插件兼容并决定是否发布 Manager

| 本次变更 | Manager 要做的事 |
| --- | --- |
| 仅调整线上约会目录或场景资源，现有读取和钩子正常 | 确认运行时同步和游戏内表现。按需更新下次发布使用的内嵌回退。 |
| 新增皮肤服装资料或固定映射 | 服装资料发布到资产仓库。固定映射变更后，发布独立皮肤插件包并验证同步。 |
| 新游戏版本改变了游戏程序集、原生入口签名或资源加载方法 | 用目标安装检查 `BD2PreviewInteractions` 和 `BD2CostumeSkins`，有不兼容时修正代码并独立发布该插件。 |
| 该安装同时使用 BrownDustX | 单独确认 BrownDustX 兼容目标版本。管理器读 Windows DLL 的 `FileVersion`，BepInEx 日志显示插件注册版本。本地适配包应同时核对这两处。 |

### 更新原生约会奖励钩子（`BD2PreviewInteractions`）

游戏大版本重新混淆 `Assembly-CSharp.dll` 时，`SpineInteractionActionController` 中的点位奖励辅助方法名通常会变化。

1. **判断失效现象**：启动目标客户端后检查 `BepInEx/LogOutput.log`。若出现：
   - `Dating native-reward hooks unavailable: System.MissingMethodException: Spine interaction point reward helper`
   则说明 `InstallNativeRewardHook` 未找到该方法；此时为避免本地注入的原生约会场景误发官方奖励请求，插件会自动禁用原生条目注入（`nativeRewardPatches == null`）。
2. **定位新混淆方法名**：使用 `Mono.Cecil`、ILSpy 或 dnSpy 对比上一版与新版客户端的 `BrownDust II_Data/Managed/Assembly-CSharp.dll`：
   - 打开 `SpineInteractionActionController`，筛选签名为 `System.Void (SpineInteractionPoint)` 的方法。
   - 以旧版已知方法（如 `2.40.15` 的 `ὢὫὯὩὡὯὣὭὠὢὧ`、`2.39.10` 的 `ὥὧὭὤὭὯὤὡὭὩὡ`）为基准，对比规范化 IL 指令体（或对照其内部触发奖励请求、访问 `RootUI` / `CurInteractionGroupId` 的逻辑），确认唯一匹配的新方法名。
3. **更新插件代码与版本号**：
   - 在 [plugins/BD2PreviewInteractions/Plugin.cs](https://github.com/LLsetnow/BrownDustPlugin/blob/main/plugins/BD2PreviewInteractions/Plugin.cs) 的 `InstallNativeRewardHook` 候选数组最前面加入新方法名，保留旧版本名称以兼容历史客户端。
   - 同步递增 [plugins/BD2PreviewInteractions/Plugin.cs](https://github.com/LLsetnow/BrownDustPlugin/blob/main/plugins/BD2PreviewInteractions/Plugin.cs) 的 `[BepInPlugin]` 版本号、对应 `.csproj` 的 `Version` 与插件仓库 `plugin-versions.json`。
4. **重建并实测验证**：
   - 在插件仓库运行 `scripts/package-plugin.ps1 -Plugin dating -GameRoot <新版游戏目录>`，并执行 `NativeDatingEntryTests`、`DatingSettingsTests`、`SpineAssetTests` 等回归测试。
   - 替换客户端插件后启动游戏，确认 `BepInEx/LogOutput.log` 出现 `Dating native-reward hooks ready.`，且原生约会列表可正常显示并进入新增场景。

### 构建与发布命令

本仓库**不使用 GitHub Actions**（已删除全部 `.github/workflows/` 工作流）；所有测试、构建与发布均在本地完成，不要新增或触发任何 GitHub Actions。

在 [BrownDustPlugin](https://github.com/LLsetnow/BrownDustPlugin) 本地构建、签名并独立发布约会或皮肤插件。BD2ModPreview 继续从独立的 [预览器仓库](https://github.com/LLsetnow/BD2ModPreview/releases/latest) 分发。

Manager 的日常改动通过 PR 合入 `staging`，到此为止不发版。每次要求从 `staging` 合入 `main` 时，按[项目协作与发布规则](../AGENTS.md) 在同一任务中完成一次新 Release。

1. 发布前核对两个分支的提交范围。将版本号、应用内「更新内容」弹窗和所有语言的更新日志经 PR 合入 `staging`。
2. 固定本次采用的 BrownDustPlugin 提交。若两个仓库不相邻，将 `BD2_PLUGIN_ROOT` 设为该仓库的 `plugins` 目录，前端和 Rust 构建使用相同来源。运行 `pnpm i18n:check`、`node --test tests/*.test.mjs`、`pnpm build`、`node scripts/test-pages.mjs` 和 `cargo test --locked --manifest-path src-tauri/Cargo.toml`，记录有额外前置条件的用例。
3. 核对发布 PR 的源提交并以 merge commit 合入 `main`。从该合并提交运行 `pnpm tauri build --features portable`，核对内嵌前端、插件页面版本和更新签名。发布后复查 GitHub 最新正式版、安装包和应用内更新清单。

## 5. 上线验收

- [ ] 记录目标游戏版本、渠道、资产提交和目录版本，并确认 Manager 读取的是同一份目录。
- [ ] 核对约会列表与资产目录，选取一个新场景及一个旧场景测试 P / 原生入口和旧开关保留。
- [ ] 核对皮肤映射列表与最新服装目录，测试新造型、现有映射和原版回退。
- [ ] 两个已安装的插件可在目标客户端加载。检查 `BepInEx/LogOutput.log` 中的实际版本和相关钩子（含 `Dating native-reward hooks ready.`），记录尚未验证的游戏内行为。
- [ ] 若本次发布 Manager，已同步更新应用内「更新内容」弹窗（`WhatsNewModal.vue` 及 `src/locales/*.json`），并验证安装后的显示和自动更新清单。只发资产时记录本次通过现有 Manager 验收的版本。

### 2.40.15 的本地示例

资产仓库目录版本为 `2026.12.03.1`，`characters.json` 为 `0.0.35`，共 212 条服装记录。相比 `0.0.34`（208 条），四个新增 ID 为 `003502`、`003694`、`067592`、`067804`，对应新增两条默认皮肤映射（`003604 → 003694` 魔法冬日、`067502 → 067592` 逾矩圣诞）与第 23 个约会场景（`illust_dating23` 对应 `067592`）。

`2.40.15` 资产仓库中 `illust_dating23.json` 已登记在清单且 `067592` 标有 `dating_id=23`，顶层 `dating` 尚缺 `23`；`4.3.6` 已在 `load_characters` 补齐 `dating_id` 回填，同时在 `BD2PreviewInteractions 0.5.3` 中适配了 `2.40.15` 变更后的原生约会奖励钩子方法名 `ὢὫὯὩὡὯὣὭὠὢὧ`。
