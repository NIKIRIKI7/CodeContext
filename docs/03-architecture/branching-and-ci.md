# Модель ветвления, синхронизация веток и обязательный CI

## Принцип работы

1. **Запрещены прямые пуши в `main` и `dev`**: любые изменения попадают в защищённые ветки только через Pull Request.
2. **Свежий тулчейн**: `rust-toolchain.toml` указывает `channel = "stable"` (последняя стабильная версия). Благодаря этому локальное окружение (`rustup`) и GitHub Actions (`dtolnay/rust-toolchain`) используют один и тот же последний стабильный компилятор, `rustfmt` и `clippy` без ручного пина версии и дрейфа.
3. **Единый обязательный чек**: джоб `CI Gate` (`ci-gate`) в `.github/workflows/ci.yml` агрегирует `quality-gate`, `test-and-release-build` и (если запускался) `linux-distros-matrix`.

## Поток веток

    feature/<topic>  ──(PR + CI Gate)──►  dev  ──(PR + CI Gate)──►  main  ──(tag vX.Y.Z)──► Release
    hotfix/<issue>   ──(PR + CI Gate)──►  main ──(fast-forward)──►  dev

## Рекомендуемые настройки GitHub Branch Protection / Ruleset (`main` и `dev`)

- **Require a pull request before merging** (минимум 1 review при командной работе; для соло-разработки разрешить bypass только после зелёного CI).
- **Require status checks to pass before merging**:
  - Включить **Require branches to be up to date before merging**.
  - Выбрать единственный обязательный чек: **`CI Gate`**.
- **Do not allow bypassing the above settings** / **Restrict force pushes** / **Restrict deletions**.
- **Merge strategy**: `Squash and merge` для `feature/* -> dev`, обычный `Merge commit` (без squash) для `dev -> main`, чтобы не возникало расхождение истории между `main` и `dev`.

## Быстрая синхронизация `dev` с `main`

    git fetch origin
    git checkout dev
    git merge --ff-only origin/main || git merge origin/main
    git push origin dev

## Локальная проверка перед коммитом (быстро)

`check_quality.bat` намеренно облегчён: только `VERSION`, `rustfmt`, `clippy` (debug), `cargo-deny` и архитектурный тест. Полный релизный прогон (`nextest`, `dhat`, `proptest`, кросс-таргеты, сборка бинарника) выполняет CI.

    cargo fmt --all
    ./check_quality.bat
