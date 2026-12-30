---
vibe-ops-template: log@2
name: checking-the-bundles-seal-with-the-security-framework
description: SecStaticCodeCheckValidity with the flags for nested code and strict validation accepts an app bundle with Finder information or a resource fork, which codesign --verify --deep --strict refuses.
kind: trap
path:
  - "apps/macos/SandboxKit/Sources/SandboxKit/AppPlace.swift"
attempted: 2026-12-27
source: Plan-007, Track 5
---

# The Security framework accepts a bundle that `codesign` refuses

> **Not current truth.** This records what was attempted on 2026-12-27 and what happened then. Check it
> against the present state before acting on it.

## What was attempted

Checking that the app's bundle is whole without starting a program: `SecStaticCodeCheckValidity`, with the flags for
nested code and strict validation, in place of `codesign --verify --deep --strict`.

## What happened

A bundle with Finder information or a resource fork on a file passed the call and was refused by `codesign`. The rest of
the product, its documents and its release go by what `codesign` answers.

## The mechanism

Not established. The call has other flags, and not all of them were tried.

## What to do instead

Ask `codesign` itself, as `signatureProblem` does. The call stays for the question it does answer, whether the bundle
on the disk meets the requirement of the process that is open.
