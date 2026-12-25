# Changelog

## [v0.5.0](https://github.com/rusticdotdev/zero-mysql/compare/derive-v0.4.0...derive-v0.5.0) - 2026-12-25

### <!-- 1 -->Bug fixes
- [**breaking**] verify column names and signedness in RefFromRow

## [v0.4.0](https://github.com/rusticdotdev/zero-mysql/compare/derive-v0.3.0...derive-v0.4.0) - 2026-12-19

### <!-- 1 -->Bug fixes
- MaybeUninit memory leak in #[derive(FromRow)]
- [**breaking**] reject duplicate columns in #[derive(FromRow)]
- accept raw identifier and _set-suffixed field names in #[derive(FromRow)]

### <!-- 9 -->Other
- [**breaking**] refactor!: classify Error by the nature of the failure

## [v0.3.0](https://github.com/rusticdotdev/zero-mysql/compare/derive-v0.2.0...derive-v0.3.0) - 2026-11-21

### <!-- 1 -->Bug fixes
- make #[derive(RefFromRow)] compile and check every column
- new syntax for release-plz

## [v0.2.0](https://github.com/elbaro/zero-mysql/compare/derive-v0.1.0...derive-v0.2.0) - 2026-02-26

### <!-- 0 -->New features
- zerocopy exec_foreach_ref

### <!-- 9 -->Other
- Revert "release: zero-mysql-derive v0.2.0"
- release: zero-mysql-derive v0.2.0
- tidy: format
- [**breaking**] tidy!: rename FromRawRow to FromRow
