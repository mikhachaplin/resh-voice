# Resh Voice — голосовой ввод для Windows (Rust/egui)

Пользователь общается по-русски. Приложение: `resh-voice.exe`, UI в `src/main.rs`, рядом лежат модули.

## Сборка и тестирование

- Сборка: `rustup run stable-x86_64-pc-windows-gnu cargo build --release` (MSVC link.exe отсутствует, только GNU).
- Перед сборкой убить resh-voice.exe: `taskkill //F //IM resh-voice.exe` — но сначала проверить, нет ли ещё resh-voice-test.exe (старые тестовые копии висят с прошлых сессий).
- Интерактивное тестирование: копия в `/tmp/rvtest/` или `/tmp/rvportable/` (Temp), скриншоты и клики через `/d/AI/Qwen4/pyenv/Scripts/python.exe` + pywin32. ВАЖНО: координаты кликов считать от клиентской области (`ClientToScreen`), скриншот — это клиентская область + мусор по краям. Клавиатурный ввод идёт только после реального клика по окну (фокус). Кириллицу вводить через буфер обмена (CF_UNICODETEXT + Ctrl+V), SendInput её ломает. Окон может быть несколько (копия пользователя + тестовая) — различать по PID через путь exe.
- Git Bash: heredoc портит `\`+переводы строк и кириллицу в некоторых случаях — патч-скрипты писать через write-файл в Temp, не через heredoc. Пути `/S` для NSIS — только с MSYS_NO_PATHCONV=1.

## Релизный процесс (ОБЯЗАТЕЛЬНО все шаги)

Пользователь требует публикацию **на GitLab И на GitHub одновременно**, плюс файлы на сайт:

1. `version` в Cargo.toml + `!define VERSION` в installer/resh-voice.nsi.
2. `cargo build --release`.
2.5. Иконка+версия в exe: после сборки ОБЯЗАТЕЛЬНО `rcedit target/release/resh-voice.exe --set-icon icon.ico` (+ version-strings). rcedit лежит в %TEMP%/windres-bin/rcedit.exe; если Temp почистили — скачать rcedit-x64.exe из github.com/electron/rcedit/releases. windres/rc.exe на машине нет, build.rs-подход не работает.
3. Установщик: `/tmp/nsisdl/nsis-3.10/makensis.exe installer/resh-voice.nsi` (NSIS portable распакован в /tmp/nsisdl; если Temp почистили — скачать nsis-3.10.zip с sourceforge заново).
4. На сервер: `scp target/release/resh-voice.exe installer/resh-voice-setup-X.Y.Z.exe root@resh-team.ru:/var/www/resh-team/server/uploads/resh-voice/` + обновить version.json там же (формат: `{"version":"X.Y.Z","url":"...resh-voice.exe","notes":"..."}` — смотреть существующий).
5. Обновить копию пользователя: `cp target/release/resh-voice.exe /d/AI/Qwen4/resh-voice.exe` и запустить. Модели лежат в `D:\AI\Qwen4\models\tinyasr\`.
6. Коммит + тег `vX.Y.Z` + push в ОБА remote: `git push gitlab main vX.Y.Z` и `git push github main vX.Y.Z`.
7. Релиз на GitHub: `gh release create vX.Y.Z --repo mikhachaplin/resh-voice --title ... --notes-file ... installer/resh-voice-setup-X.Y.Z.exe target/release/resh-voice.exe` (gh залогинен как mikhachaplin).
8. Релиз на GitLab: API с токеном из `git remote get-url gitlab` — загрузить файлы через `/projects/mikhachaplin%2Fresh-voice/uploads`, затем POST release с asset links вида `https://gitlab.com/-/project/90857242/uploads/<hash>/<file>` (project-relative ссылки НЕ работают, только /-/project/). Описание двуязычное.
9. Проверять скачивание: curl на этой машине часто отдаёт 000 по https — использовать `powershell Invoke-WebRequest -Method Head` для проверки (200/206 = ок).

Репозитории: gitlab.com/mikhachaplin/resh-voice (public) и github.com/mikhachaplin/resh-voice (public). Лицензия Apache-2.0.

## Архитектурные факты

- Все данные portable — рядом с exe: dictaphone-config.json, dictaphone-journal.bin, models/tinyasr/. Модели (~36 МБ gz) докачиваются с resh-team.ru/uploads/models/tinyasr/ при первом запуске (flate2).
- Одна метка на запись (миграция с 0.8.0). Граф рисует эмодзи метки в узлах.
- Статус — всплывающий тост (4 сек), нижней панели нет. Логи — dictaphone.log.
- Ctrl+C над карточкой копирует текст записи (thread_local HOVER_ENTRY).
- Ссылки на сайт — с UTM через with_utm() (utm_source=resh-voice).
- Хоткеи захватываются нажатием (VK-коды, без зависимости от раскладки); Win-клавишу захватить нельзя.
