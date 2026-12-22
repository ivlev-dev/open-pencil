# TODO: паритет Rust + Slint rewrite

Ветка: `feat/rust-slint-rewrite`. Базовая реализация уже есть: Rust-воркспейс, Slint Material 3 UI, локальная библиотека проектов (redb + файлы), граф документа, редактор, текст/layout, GPU/CPU-рендер, `.fig/.jam/.deck`, PNG, SVG, CLI/MCP и ACP-клиент opencode с `question`/permissions. Ниже — всё, что осталось до полного паритета с текущим приложением.

## 1. Редактор и документ

- [ ] Pen/Pencil: полноценное векторное редактирование, vector network, пути, кривые, узлы/сегменты, hit-test и изменение геометрии.
- [ ] Scale, Eyedropper, Comment, Connector, ShapeWithText/Sticky/Board-специфичные инструменты — реальная функциональность вместо подсказок.
- [ ] Resize-хэндлы на канвасе, изменение размеров/поворота мышью, поворот selection overlay по факту rotation.
- [ ] Полный набор эффектов: drop/inner shadow, layer/background blur, glass/progressive blur, noise/dither/texture, mesh-градиенты, shader paints, SkSL→WGSL/fallback.
- [ ] Маски, blend modes (все режимы), clipping повёрнутых контейнеров, изоляция opacity групп, P3/wide-gamut и color management.
- [ ] Изображения: декодирование, текстурный пул, image fill/adjustments, crop/scale mode, вставка из буфера/файла, векторные/image-ассеты.
- [ ] Rich text: runs, inline-объекты, списки, ellipsis/maxLines, text-on-path, derived glyphs, точные метрики/переносы Parley vs Skia.
- [ ] Text editing: inline-редактирование на канвасе, IME, выделение/каретка/selection rects, word-boundary hit-test, применение font family/align/line-height/letter-spacing из UI.
- [ ] Auto layout: полный набор flex/grid, constraints, absolute, sizing hug/fill/fixed/percent, min/max, baseline alignment, dirty-scope/инкрементальный пересчёт.
- [ ] Страницы: переименование/удаление/перемещение, порядок, копирование между страницами, корректный undo для всех навигационных/структурных действий.
- [ ] Компоненты/инстансы: автoсинхронизация при изменении мастера, вложенные инстансы/override-контексты, component properties, variants, slots, behaviours, library/updates.
- [ ] Переменные: Easing/Timing-типы, формулы, связывание paints/effects/text/layout, UI-редактор коллекций/режимов/токенов, design-tokens DTCG import/export.
- [ ] Плагины/plugin data, comments, annotations, lint/design-check, motion/animation, presentation/play-режим, FigJam/Slides-специфика.

## 2. Slint UI/UX

- [ ] Полные панели: Components/Assets, Variables/Tokens, Prototype, Motion/Animate, Code, AI settings, Lint, Export, comments.
- [ ] Полный инспектор: Fill (solid/linear/radial/image/mesh/shader, alpha, stops drag), Stroke (align/cap/join/dash), Effects, Layout/Grid, Constraints, Typography (family/align/line-height/features/variations), Component properties, Variable binding pickers.
- [ ] Дерево слоёв: виртуализация, drag-and-drop reorder/reparent, multi-select, rename inline, бейджи/иконки типов, поиск/фильтр, shared styles.
- [ ] Command palette (`Mod+K`), полноценные меню/контекстные меню, тултипы/доступность, адаптивная раскладка и мобильный режим (если нужен).
- [ ] i18n: 12 локалей (en/ru/ar/de/es/fr/it/ja/ko/pl/pt-BR/zh-CN), RTL, переключатель языка.
- [ ] Настройки: все разделы текущего приложения, темы/акцент, масштаб интерфейса, motion policy, AI-настройки/провайдеры, MCP, privacy/diagnostics.
- [ ] Системные интеграции: системный file dialog, drag-and-drop файлов, системный буфер обмена (Figma/Sketch/PNG/SVG/HTML), deep links, updater, single instance, tray/меню, недавние файлы ОС.
- [ ] Онбординг/пустые состояния/ошибки/уведомления (snackbar) во всех сценариях.

## 3. Форматы и IO

- [ ] `.fig/.jam/.deck`: полный typed-конвертер без потерь (variables, styles, components, motion, comments, slides, rich text, vector network, derived data), инкрементальный save/diff, patch-редактирование, проверка открытия в Figma.
- [ ] `.pen` reader (pen.dev/Pencil) → Document.
- [ ] `.sketch` reader → Document.
- [ ] `.drawio/.dio/.drawio.png/.drawio.svg` reader/writer.
- [ ] Mermaid reader.
- [ ] Markdown/DESIGN.md/spec bundle импорт/экспорт.
- [ ] HTML/CSS/Tailwind/JSX import/export (Blitz/dom-css паритет).
- [ ] SVG: CSS `<style>`, clip-path/mask/markers/patterns, raster `<image>`, filters, полный path/арка, точные метрики текста; согласовать визуальный рендер Vector path (сейчас bounds-fallback в PNG/GPU).
- [ ] PDF, PPTX, Lottie/dotLottie, DTCG design tokens.
- [ ] Figma clipboard (Kiwi) и Sketch pasteboard (macOS).
- [ ] Растровые форматы JPG/WEBP/анимации, thumbnails/превью, оптимизация больших документов.
- [ ] Починить/покрыть тестами round-trip radial gradient в `.fig` (сдвиг центра при чтении).

## 4. AI и opencode ACP

- [ ] Живой E2E с реальным `opencode acp`: `initialize`, сессии, resume, модели/effort/mode, streaming, cancel, subagents.
- [ ] Полный managed config/политики opencode (паритет с текущим `desktop/src/host/opencode.rs`), включая точечную санитизацию agents/agents и проверки symlink/конфигов.
- [ ] Аудит-лог ACP в приватный JSONL с ротацией/правами; подключение `ModeChange`/`FileConsent` в единый поток диалогов.
- [ ] Windows Job Object для kill дерева процессов opencode.
- [ ] Встроенный MCP-сервер OpenPencil для подключения собственных tools к opencode-сессии (сейчас политика авто-разрешения есть, сам сервер подключается отдельно).
- [ ] AI-инструменты генерации изображений/векторов, стоковых фото и веб-поиска через прямые API (по решению пользователя), UI-настройки ключей/провайдеров, credential storage/keychain.
- [ ] Опционально позже: QuickJS/Figma Plugin API и CLI `eval`.

## 5. Инструменты, CLI, MCP

- [ ] Довести число tools до паритета (~128): components/instances/variables/styles/layout/effects/export/clipboard/find/lint/tokens и т.д.
- [ ] MCP: HTTP/loopback/Unix socket, auth/токены, discovery, resources/prompts, progress/cancel, файловый consent, SSE/WebSocket.
- [ ] CLI: remote-команды к запущенному приложению (IPC/HTTP/WS bridge), live document/selection/tool, headless export всех форматов, работа с библиотекой проектов (`open-pencil-store`).
- [ ] CLI: команды `documents`, `tokens`, `variables`, `libraries`, `lint`, `find`, `query`, `settings`, `tool` и остальные из текущего CLI.
- [ ] `open-pencil-api`/`open-pencil-script`: публичный API-фасад и опциональный JS-рантайм.
- [ ] Таймауты/бюджеты выполнения инструментов, идемпотентность, подробные JSON-RPC ошибки.

## 6. Производительность и память

- [ ] Профилирование и замеры против текущего TS-приложения на одном наборе фикстур; зафиксировать метрики ≥3×/≥5× и лимиты RSS.
- [ ] Тайлинг/кэши/атласы между кадрами, damage-регионы, GPU glyph-атлас между кадрами, батчинг градиентов/путей.
- [ ] GPU: Vello/lyon для polygon/star/vector path, stroke/dash, эффекты и маски на GPU; offscreen-слои для opacity/blend/blur.
- [ ] Память: hot/cold арены Node, ChildPool, интернирование строк, ленивая материализация страниц `.fig`, лимиты кэшей, уменьшение raw-passthrough в snapshot.
- [ ] Инкрементальный layout и dirty-scope, фоновая обработка импорта/экспорта/сжатия/декодирования.
- [ ] Бенчмарки в CI (запуск, открытие большого `.fig`, pan/zoom, layout, PNG/SVG экспорт, ACP-стриминг), memory/leak-тесты.

## 7. Надёжность, безопасность, тесты

- [ ] Fuzz-цели для `.fig`, SVG, ACP, MCP, JSON-RPC, парсеров шрифтов; property-тесты и corpus.
- [ ] Устранить пиковую память `open-pencil-fig` на zip/zstd-бомбах (лимиты до декомпрессии).
- [ ] Полные platform-specific проверки: symlink/junction/TOCTOU на Windows/macOS, атомарная запись/fsync на Windows (FlushFileBuffers/ReplaceFile).
- [ ] Пароль/шифрование at-rest для библиотеки при необходимости, политика прав Windows ACL.
- [ ] Golden/visual-regression база нового рендера, headless-скриншоты UI, тесты на всех 3 платформах.
- [ ] Проверка `cargo deny`/REUSE/лицензий на полном наборе крейтов; актуализировать allowlist/notices.
- [ ] Удалить разрешённые warnings в `desktop/deny.toml` (unused allow-записи) и проверить политику после обновлений Slint/winit.

## 8. Платформы, упаковка, релиз

- [ ] Сборка и упаковка для Linux/Windows/macOS (bundle, установщики, иконки, подписи/нотаризация при необходимости).
- [ ] Системные шрифты и шрифтовые каталоги на всех платформах, WOFF2-декодер/web-шрифты.
- [ ] Платформенные интеграции: keychain/credentials (Linux Secret Service, Windows Credential Manager, macOS Keychain), обновления, deep links, single instance.
- [ ] CI: сборка/тесты/clippy/fmt/deny новых крейтов на 3 ОС, артефакты релиза.
- [ ] Документация: README нового приложения, руководство пользователя, миграция с Vue/Tauri, changelog-фрагменты, обновление AGENTS.md/карты репозитория.
- [ ] Финальный parity gate: сверить все фичи/форматы/сценарии со старым приложением, прогнать визуальные/интеграционные тесты.
- [ ] Cutover: удалить/архивировать Vue/Tauri-приложение и старые пакеты после подтверждённого паритета; обновить релизные скрипты и документацию.
