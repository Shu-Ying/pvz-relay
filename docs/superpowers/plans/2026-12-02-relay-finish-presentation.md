# Relay Finish Presentation Implementation Plan

> **For agentic workers:** Use superpowers:subagent-driven-development or superpowers:executing-plans. Steps use checkboxes for tracking.

**Goal:** Give ordinary wins a one-second victory transition and show a synchronized, read-only ten-second report at the end of a run.

**Architecture:** The room owns the finish deadline and aggregate results. Each lawn reports effective damage through the authenticated room transport. Results travel in optional records alongside existing room snapshots.

**Tech Stack:** Rust room service, C++20 client, existing bilingual localization generator.

**Spec:** [联机通关过场与整趟结算](../specs/2026-12-02-relay-finish-presentation-design.md)

## Global Constraints

- Use the existing room transfer, delivery, and reconnect identities. Existing clients can ignore the new records.
- Project agreement limits assistant verification to static checks, MSVC `cl /Zs` for C++, and resource checks. The user runs builds and tests.
- Preserve unrelated working changes and keep the result page read-only, with automatic room return.

## Review Focus

Report retries and lost acknowledgments, final-hit accounting, distributed burn ownership, stage versus run lifetime, and late/reconnecting finish snapshots.

## Tasks

- [x] Add the room ledger for reported damage and confirmed deliveries, preserving participant identity through stage changes. Cover cumulative reports, replay, refunds, cross-stage totals, final clear, and result deadlines with targeted room regressions for the user to run.
- [x] Extend room snapshots and clear/synchronization reporting with finish timing, stats transport, and cross-lawn burn ownership. Gate new client commands on advertised support.
- [x] Capture actual damage removed from enemy health and armor in the existing damage paths. Include delayed burn through breach attribution and exclude overkill and non-player damage.
- [x] Draw the localized victory presentation and results from server state. Hide battle controls during presentation, preserve the existing next-stage route, and show one read-only results table for victory or defeat.
- [x] Update current-flow documentation, regenerate both localized resources and glyphs as required by the project, and run fresh static checks across touched sources.
