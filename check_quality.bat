@echo off
setlocal enabledelayedexpansion
chcp 65001 >nul

echo ====================================================================
echo               CodeContext: Полный контроль качества кода
echo ====================================================================
echo.

:: 1. Проверка синхронизации файла VERSION с корневым Cargo.toml
echo [1/8] Проверка соответствия VERSION и Cargo.toml...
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
echo [2/8] Проверка форматирования (cargo fmt)...
cargo fmt --all -- --check
if %ERRORLEVEL% neq 0 (
    echo [ОШИБКА] Форматирование кода не соответствует rustfmt.toml!
    echo Запустите 'cargo fmt --all' для автоматического исправления.
    goto :fail
)
echo.

:: 3. Строгий статический анализ (Clippy со всеми таргетами)
echo [3/8] Запуск Clippy (-D warnings)...
cargo clippy --workspace --all-targets -- -D warnings
if %ERRORLEVEL% neq 0 (
    echo [ОШИБКА] Clippy обнаружил предупреждения или ошибки!
    goto :fail
)
echo.

:: 4. Проверка безопасности зависимостей, лицензий и банов (cargo-deny)
echo [4/8] Проверка лицензий и уязвимостей (cargo deny)...
where cargo-deny >nul 2>nul
if %ERRORLEVEL% neq 0 (
    echo [ИНФО] cargo-deny не установлен, шаг пропущен.
) else (
    cargo deny check
    if !ERRORLEVEL! neq 0 (
        echo [ОШИБКА] Обнаружены нарушения в deny.toml!
        goto :fail
    )
)
echo.

:: 5. Архитектурный фитнес-тест DDD и Ports & Adapters
echo [5/8] Проверка архитектурных границ (architecture.rs)...
cargo test --package app --test architecture -- --nocapture
if %ERRORLEVEL% neq 0 (
    echo [ОШИБКА] Нарушены архитектурные инварианты DDD или Ports ^& Adapters!
    goto :fail
)
echo.

:: 6. Модульные и интеграционные тесты воркспейса (nextest / cargo test)
echo [6/8] Запуск тестов воркспейса (Release)...
where cargo-nextest >nul 2>nul
if %ERRORLEVEL% equ 0 (
    cargo nextest run --workspace --release
) else (
    echo [ИНФО] cargo-nextest не найден, используем cargo test...
    cargo test --workspace --release
)
if %ERRORLEVEL% neq 0 (
    echo [ОШИБКА] Тесты воркспейса завершились сбоем!
    goto :fail
)
echo.

:: 7. Математический контроль аллокаций кучи (dhat)
echo [7/8] Проверка инвариантов аллокаций кучи (dhat heap allocations)...
cargo test --release --package scanner --test heap_allocations -- --test-threads=1 --nocapture
if %ERRORLEVEL% neq 0 (
    echo [ОШИБКА] Нарушен инвариант аллокаций памяти ^(dhat^) в crates/scanner!
    goto :fail
)
cargo test --release --package ui --test ui_allocations -- --nocapture
if %ERRORLEVEL% neq 0 (
    echo [ОШИБКА] Нарушен инвариант аллокаций памяти ^(dhat^) в crates/ui!
    goto :fail
)
echo.

:: 8. Property-based фаззинг парсера и песочницы (proptest)
echo [8/8] Запуск фаззинг-инвариантов (proptest)...
cargo test --package apply --test proptest_invariants --release -- --nocapture
if %ERRORLEVEL% neq 0 (
    echo [ОШИБКА] Proptest обнаружил регрессию или сбой инварианта!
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
