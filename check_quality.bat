@echo off
setlocal enabledelayedexpansion
chcp 65001 >nul

echo ====================================================================
echo        CodeContext: Быстрый локальный контроль качества (ПК)
echo ====================================================================
echo.

:: 1. Проверка синхронизации файла VERSION с корневым Cargo.toml
echo [1/5] Проверка соответствия VERSION и Cargo.toml...
if not exist VERSION (
    echo [ОШИБКА] Файл VERSION не найден в корне проекта!
    goto :fail
)

set /p FILE_VER=<VERSION
set FILE_VER=!FILE_VER: =!

findstr /b /c:"version = \"!FILE_VER!\"" Cargo.toml >nul 2>nul
if %ERRORLEVEL% neq 0 (
    echo [ОШИБКА] Рассинхронизация версий!
    echo   Значение в VERSION: [!FILE_VER!]
    echo   Соответствующая строка 'version = "!FILE_VER!"' не найдена в начале Cargo.toml.
    goto :fail
)
echo       Версии синхронизированы: v!FILE_VER!
echo.

:: 2. Проверка форматирования (rustfmt)
echo [2/5] Проверка форматирования (cargo fmt)...
cargo fmt --all -- --check
if %ERRORLEVEL% neq 0 (
    echo [ОШИБКА] Форматирование кода не соответствует rustfmt.toml!
    echo Запустите 'cargo fmt --all' для автоматического исправления.
    goto :fail
)
echo.

:: 3. Строгий статический анализ (Clippy в dev-профиле, быстро)
echo [3/5] Запуск Clippy (-D warnings, --locked)...
cargo clippy --workspace --all-targets --locked -- -D warnings
if %ERRORLEVEL% neq 0 (
    echo [ОШИБКА] Clippy обнаружил предупреждения или ошибки!
    goto :fail
)
echo.

:: 4. Проверка безопасности зависимостей, лицензий и банов (cargo-deny)
echo [4/5] Проверка лицензий и уязвимостей (cargo deny)...
where cargo-deny >nul 2>nul
if %ERRORLEVEL% neq 0 (
    echo [ОШИБКА] cargo-deny не установлен. Установите: cargo install cargo-deny --locked
    goto :fail
)
cargo deny check
if %ERRORLEVEL% neq 0 (
    echo [ОШИБКА] Обнаружены нарушения в deny.toml!
    goto :fail
)
echo.

:: 5. Архитектурный фитнес-тест DDD и Ports & Adapters (debug, быстро)
echo [5/5] Проверка архитектурных границ (architecture.rs)...
cargo test --package app --test architecture --locked -- --nocapture
if %ERRORLEVEL% neq 0 (
    echo [ОШИБКА] Нарушены архитектурные инварианты DDD или Ports ^& Adapters!
    goto :fail
)
echo.

:: Итог
echo ====================================================================
echo [УСПЕХ] Быстрые локальные проверки качества пройдены!
echo         Полный прогон (nextest, dhat, proptest, кросс-таргеты)
echo         выполняется в CI (job CI Gate).
echo ====================================================================
endlocal
exit /b 0

:fail
echo.
echo ====================================================================
echo [ПРОВАЛ] Проверка качества кода не пройдена. Исправьте ошибки выше.
echo ====================================================================
endlocal
exit /b 1
