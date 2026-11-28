// One integration-test binary for the whole suite. Each former top-level
// tests/<name>.rs file is now a module under tests/suite/, so Cargo links the
// crate once instead of fifty-one times (PRINCIPLE-010 R8, ADR-139).
mod suite;
