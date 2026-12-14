# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Cargo workspace skeleton: `ghostty-vt-sys`, `zookeepr-vt`, `zookeepr-proto`, `zookeepr`, `zookeepr-app` and the
  test-only `zookeepr-testkit`.
- `zookeepr core serve` runs the per-environment core daemon (Linux): single instance per home, owner-only socket,
  exits after 60 s with no terminals and no clients.
- `zookeepr core status`, `zookeepr core stop` and `zookeepr core restart [--if-idle]`.
- Crash-loop protection: three unclean starts within five minutes start the daemon in safe mode without resuming
  terminals.
