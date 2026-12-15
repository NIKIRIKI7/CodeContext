@echo off
setlocal enabledelayedexpansion
chcp 65001 >nul

echo ====================================================================
echo        CodeContext: Полный контроль качества кода (синхронизировано с CI)
echo ====================================================================
echo.

:: 1. Проверка синхронизации файла VERSION с корневым Cargo.toml
echo [1/10] Проверка соответствия VERSION и Cargo.toml...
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
echo [2/10] Проверка форматирования (cargo fmt)...
cargo fmt --all -- --check
if %ERRORLEVEL% neq 0 (
    echo [ОШИБКА] Форматирование кода не соответствует rustfmt.toml!
    echo Запустите 'cargo fmt --all' для автоматического исправления.
    goto :fail
)
echo.

:: 3. Строгий статический анализ (Clippy со всеми таргетами и --locked)
echo [3/10] Запуск Clippy (-D warnings, --locked)...
cargo clippy --workspace --all-targets --locked -- -D warnings
if %ERRORLEVEL% neq 0 (
    echo [ОШИБКА] Clippy обнаружил предупреждения или ошибки!
    goto :fail
)
echo.

:: 4. Проверка безопасности зависимостей, лицензий и банов (cargo-deny)
echo [4/10] Проверка лицензий и уязвимостей (cargo deny)...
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

:: 5. Архитектурный фитнес-тест DDD и Ports & Adapters
echo [5/10] Проверка архитектурных границ (architecture.rs)...
cargo test --package app --test architecture --locked -- --nocapture
if %ERRORLEVEL% neq 0 (
    echo [ОШИБКА] Нарушены архитектурные инварианты DDD или Ports ^& Adapters!
    goto :fail
)
echo.

:: 6. Проверка совместимости с FreeBSD и Linux musl (как в CI)
echo [6/10] Проверка кросс-таргетов FreeBSD и Linux musl...
rustup target add x86_64-unknown-freebsd x86_64-unknown-linux-musl
if %ERRORLEVEL% neq 0 (
    echo [ОШИБКА] Не удалось установить цели FreeBSD/Linux musl!
    goto :fail
)
cargo check --locked --target x86_64-unknown-freebsd -p core -p config -p scanner -p apply
if %ERRORLEVEL% neq 0 (
    echo [ОШИБКА] Ошибка проверки для x86_64-unknown-freebsd!
    goto :fail
)
cargo check --locked --target x86_64-unknown-linux-musl -p core -p config -p scanner -p apply
if %ERRORLEVEL% neq 0 (
    echo [ОШИБКА] Ошибка проверки для x86_64-unknown-linux-musl!
    goto :fail
)
echo.

:: 7. Модульные и интеграционные тесты воркспейса (nextest / cargo test)
echo [7/10] Запуск тестов воркспейса (Release, --locked)...
where cargo-nextest >nul 2>nul
if %ERRORLEVEL% equ 0 (
    cargo nextest run --workspace --release --locked
) else (
    echo [ИНФО] cargo-nextest не найден, используем cargo test...
    cargo test --workspace --release --locked
)
if %ERRORLEVEL% neq 0 (
    echo [ОШИБКА] Тесты воркспейса завершились сбоем!
    goto :fail
)
echo.

:: 8. Математический контроль аллокаций кучи (dhat)
echo [8/10] Проверка инвариантов аллокаций кучи (dhat heap allocations)...
cargo test --release --locked --package scanner --test heap_allocations -- --test-threads=1 --nocapture
if %ERRORLEVEL% neq 0 (
    echo [ОШИБКА] Нарушен инвариант аллокаций памяти ^(dhat^) в crates/scanner!
    goto :fail
)
cargo test --release --locked --package ui --test ui_allocations -- --nocapture
if %ERRORLEVEL% neq 0 (
    echo [ОШИБКА] Нарушен инвариант аллокаций памяти ^(dhat^) в crates/ui!
    goto :fail
)
echo.

:: 9. Property-based фаззинг парсера и песочницы (proptest)
echo [9/10] Запуск фаззинг-инвариантов (proptest)...
cargo test --package apply --test proptest_invariants --release --locked -- --nocapture
if %ERRORLEVEL% neq 0 (
    echo [ОШИБКА] Proptest обнаружил регрессию или сбой инварианта!
    goto :fail
)
echo.

:: 10. Сборка release-бинарника и smoke-тест
echo [10/10] Сборка release-бинарника и smoke-тест (--version)...
cargo build --release --locked --package app
if %ERRORLEVEL% neq 0 (
    echo [ОШИБКА] Сборка release-бинарника завершилась сбоем!
    goto :fail
)
target\release\app.exe --version
if %ERRORLEVEL% neq 0 (
    echo [ОШИБКА] Smoke-тест бинарника (--version) завершился сбоем!
    goto :fail
)
echo.

:: Итог
echo ====================================================================
echo [УСПЕХ] Все проверки качества кода успешно пройдены!
echo         Кодовая база стабильна и готова к коммиту.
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
