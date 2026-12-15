# ADR-004: Порты Intelligence — скелетоны сигнатур и граф зависимостей

* **Статус:** Принято
* **Контекст:** Режим `PackContentMode::SignaturesOnly` и автоподтягивание зависимостей требуют разбора исходного кода по языкам, но `core` обязан оставаться свободным от конкретных парсеров (см. ADR-001 и `test_2_generic_subdomain_acl_isolation`).

## Решение
1. **Объявить в домене два порта** (`crates/core/src/packing/ports/analyzer.rs`):
   * `CodeSkeletonPort::write_skeleton<S: SkeletonSink>` — сворачивание тел функций в сигнатуры.
   * `DependencyGraphPort::build_dependency_graph` — построение `DependencyGraph` по гидратированным файлам.
2. **Реализовать порты в `scanner`** как инфраструктурном ACL: `CodeSkeletonizer` (лексер `lexer_fsm` + brace/indent-диалекты) и `CodeDependencyAnalyzer` (экстрактор импортов + резолвер путей с учётом `tsconfig`, workspace-корней Rust и namespace C#).
3. **Параметризовать `PackService` портами с passthrough-дефолтами:**
   `PackService<S, C, K = PassthroughSkeletonizer, D = EmptyDependencyGraphBuilder>`. Тесты, headless-режим и `Justfile`-рецепты не тянут парсеры, а `di::AppContainer` подключает реальные адаптеры через `PackService::with_analyzers`.
4. **Писать скелет через `SkeletonSink`**, а не возвращать `String`: выходная строка преаллоцируется по `raw.len()`, поэтому `dhat`-инвариант «1 строка + 1 вектор на прогон» сохраняется и для `SignaturesOnly` (профиль 1.7b в `crates/scanner/tests/heap_allocations.rs`).
5. **Хранить происхождение выбора в агрегате `Project`** (`SelectionOrigin::Manual` / `AutoDependency { min_depth }`), а не в UI: домен сам решает, какие автозависимости осиротели после снятия основного файла.
6. **Ограничивать замыкание явными параметрами пресета:** `max_depth` (1–8) и `max_added_files` (1–200), чтобы «взрыв барреля» (index/re-export) не превращал выбор в весь проект.

## Последствия
* `scanner` стал толще, но границы слоёв не нарушены: `core` по-прежнему не знает про `ignore`, `rayon` и синтаксис конкретных языков, а архитектурный тест `test_1`/`test_2` это подтверждает.
* Новый язык добавляется в двух местах `scanner` (`analysis/lexer_fsm.rs` + `dependencies/extractor.rs`) без изменений в домене и UI.
* Ошибка или отставание парсера не ломает упаковку: passthrough-дефолт всегда возвращает исходный текст, а пустой граф даёт пустое замыкание.
* Стоимость поддержки — тесты `skeleton_invariants` и `dependency_graph_invariants` с адверсариальными входами (оборванные строки, ложные `import` в комментариях, циклы, self-loops).
