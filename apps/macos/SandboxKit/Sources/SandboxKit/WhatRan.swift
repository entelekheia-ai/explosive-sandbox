// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore

/// What ran and what `verify` answered of it, in words. The core says which answer stands and why there can be none. Nothing here
/// judges: the word `verified` is the kept answer's, and what is not known is said by its name with a neutral mark.
///
/// Every text is made ready to draw as plain text.
public struct ShownWhatRan: Equatable, Sendable {
  /// A name, what is said of it, and a mark where one says more than the words.
  public struct Line: Equatable, Sendable {
    public var mark: Mark?
    public let name: String
    public let text: String
  }

  /// What the record says, which no comparison is needed for.
  public let facts: [Line]
  /// The mark of the answer; absent while there is none, which is nothing good nor bad.
  public let mark: Mark?
  /// The answer that stands, with what it lets through, or that there is none.
  public let headline: String
  /// When and by what the answer was made, or why there is none; empty when there is nothing to say.
  public let detail: String
  public let reasons: [Line]
  /// What vouches for the packages, a line for each manager.
  public let vouched: [Line]
  /// The sentence of `verify` itself, cut; empty when there is none.
  public let summary: String
  /// Whether an answer stands, one that says there is none included.
  public let isAnswered: Bool
  /// Whether the kept answer that stands is `verified`.
  public let isVerified: Bool
  /// Why the run cannot be compared with a commit of its own; absent when it can be asked.
  public let cannot: String?

  /// Nothing for a run that has not ended.
  public init?(_ run: Run) {
    guard let ran = run.whatRan else { return nil }
    let answer = run.answers?.standing
    // The words of an answer that is none can have another meaning, as those of a later version.
    let vouched = answer.flatMap { $0.result == "none" ? nil : Self.vouched($0) } ?? []
    facts = Self.facts(ran, isVouched: !vouched.isEmpty)
    self.vouched = vouched
    isAnswered = answer != nil
    isVerified = answer?.result == "verified"
    cannot = ran.noAnswer.map { Shown.plain($0, max: 300) } ?? (Self.folder(run) == nil ? "The record does not say which folder ran." : nil)
    guard let answer else {
      mark = nil
      reasons = []
      summary = ""
      let others = run.answers?.count ?? 0
      if others > 0 {
        headline = "checked only against another commit"
        detail = [cannot ?? "", "No answer about its own commit is kept."].filter { !$0.isEmpty }.joined(separator: " ")
      } else {
        headline = cannot == nil ? "not checked yet" : "cannot be checked"
        detail = cannot ?? ""
      }
      return
    }
    switch answer.result {
    case "verified": mark = .ok
    case "differs": mark = .error
    default: mark = .neutral
    }
    let of = answer.commit.map { "against commit \(Self.short($0))" } ?? ""
    let when = Shown.moment(answer.at).map { $0.formatted(date: .abbreviated, time: .shortened) } ?? Shown.plain(answer.at)
    let made = [when, of, "by version \(Shown.plain(answer.by, max: 20))"].filter { !$0.isEmpty }.joined(separator: " · ")
    if answer.result == "none" {
      headline = "no answer"
      let why = answer.refusal ?? "a later version answered in a word that this one does not know"
      detail = "\(Shown.plain(why, max: 400)) (\(made))"
      reasons = []
      summary = ""
      return
    }
    headline = ([Shown.plain(answer.result)] + Self.letThrough(answer, unneeded: ran.unneeded)).joined(separator: " · ")
    detail = made
    var reasons = answer.reasons.map(Self.reason)
    if answer.reasonsLeftOut > 0 {
      reasons.append(Line(mark: .neutral, name: "", text: "and \(answer.reasonsLeftOut) more reasons"))
    }
    self.reasons = reasons
    summary = Shown.plain(answer.summary, max: 1200)
  }

  /// The absolute path of the folder that ran, as it is written; nothing when the record has none that a program can be given.
  static func folder(_ run: Run) -> String? {
    run.whatRan?.project.flatMap { $0.hasPrefix("/") && !$0.utf8.contains(0) ? $0 : nil }
  }

  /// The word of the answer that stands for a run in a list, and its mark; nothing when none stands.
  public static func result(of entry: Entry) -> (word: String, mark: Mark)? {
    switch entry.answer {
    case nil: return nil
    case "verified": return ("verified", .ok)
    case "differs": return ("differs", .error)
    case "none": return ("no answer", .neutral)
    case let word?: return (Shown.plain(word, max: 24), .neutral)
    }
  }

  private static func facts(_ ran: WhatRan, isVouched: Bool) -> [Line] {
    var lines: [Line] = []
    if let commit = ran.commit {
      let beside: String
      switch ran.notTheCommits {
      case 0?: beside = ""
      case let others?: beside = ", and \(many(others, "file or folder that differs", "files or folders that differ"))"
      case nil: beside = ", and what differs from it is not known"
      }
      lines.append(Line(mark: ran.notTheCommits == nil ? .neutral : nil, name: "Commit", text: short(commit) + beside))
    }
    if let files = ran.files {
      let tests = ran.testFiles == 0 ? "" : ", with \(many(ran.testFiles, "test file", "test files")) among them"
      lines.append(Line(name: "Files", text: "\(files)\(tests)"))
    }
    // The answer says more of them than the caches do.
    for one in isVouched ? [] : ran.packages {
      let manager = Shown.plain(one.manager)
      let parts: [(UInt64, String)] = [
        (one.intact, "the same as in \(manager)'s cache"), (one.altered, "not as in \(manager)'s cache"),
        (one.unconfirmed, "not checked yet"), (one.doubted, "whose name or source does not agree"),
        (one.loose, "that are no package"),
      ]
      let text = parts.filter { $0.0 > 0 }.map { "\($0.0) \($0.1)" }.joined(separator: " · ")
      if !text.isEmpty { lines.append(Line(mark: mark(ofManager: one.manager), name: "\(manager) packages", text: text)) }
    }
    if ran.unneeded > 0 {
      lines.append(
        Line(name: "Left out", text: "\(many(ran.unneeded, "folder", "folders")) beside the packages, that a build does not need"))
    }
    if let changed = ran.changed {
      let parts = [(changed.created, "created"), (changed.modified, "modified"), (changed.deleted, "deleted")]
      let text = parts.filter { $0.0 > 0 }.map { "\($0.0) \($0.1)" }.joined(separator: " · ")
      let whole = changed.isWhole ? "" : ", but not every file could be read"
      lines.append(Line(name: "Changed by the run", text: (text.isEmpty ? "nothing" : text) + whole))
    }
    let kept = ran.declarations.prefix(3).map {
      Line(name: "Certificate", text: "\(Shown.plain($0.testedAt)) · \(Shown.plain($0.file, max: 100))")
    }
    lines += kept
    let more = ran.declarations.count - kept.count
    if more > 0 { lines.append(Line(name: "", text: "and \(more) more")) }
    if ran.declarationsCut {
      lines.append(
        Line(
          mark: .neutral, name: kept.isEmpty ? "Certificate" : "",
          text: "there may be more: this Mac has too many records, and not every record was looked at"))
    }
    return lines
  }

  /// What an answer lets through, which stands beside its word.
  private static func letThrough(_ answer: Answer, unneeded: UInt64) -> [String] {
    var parts: [String] = []
    if answer.excepted > 0 { parts.append("\(many(answer.excepted, "file", "files")) not checked") }
    if unneeded > 0 { parts.append("\(many(unneeded, "folder", "folders")) left out") }
    if answer.testFiles > 0 { parts.append("with \(many(answer.testFiles, "test file", "test files"))") }
    if answer.outsideLockfile > 0 {
      parts.append("\(many(answer.outsideLockfile, "package", "packages")) outside the lockfile")
    }
    if answer.offline {
      switch answer.offlineBecause {
      case "requested": parts.append("no registry asked, as was chosen")
      case "policy": parts.append("no registry asked, by the policy")
      case "not-approved": parts.append("no registry asked, since nobody approved it")
      case let why?: parts.append("no registry asked: \(quoted(why))")
      case nil: parts.append("no registry asked")
      }
    }
    return parts
  }

  private static func reason(_ reason: Reason) -> Line {
    let of = reason.manager.map { "\(Shown.plain($0)) " } ?? ""
    let one = reason.count == 1
    let (mark, words): (Mark, String)
    switch reason.why {
    case "tracked-differ": (mark, words) = (.error, one ? "tracked file differs" : "tracked files differ")
    case "tracked-missing": (mark, words) = (.error, one ? "tracked file was missing" : "tracked files were missing")
    case "folders-differ": (mark, words) = (.error, one ? "folder differs" : "folders differ")
    case "packages-altered": (mark, words) = (.error, one ? "\(of)package was altered" : "\(of)packages were altered")
    case "packages-not-signed":
      (mark, words) = (.error, one ? "\(of)package is not the one its registry has" : "\(of)packages are not the ones their registry has")
    case "other-files":
      (mark, words) = (.neutral, one ? "path is neither the commit's nor a package's" : "paths are neither the commit's nor a package's")
    case "packages-unproven":
      (mark, words) = (.neutral, one ? "\(of)package has nothing that vouches for it" : "\(of)packages have nothing that vouches for them")
    case "workspaces-unknown":
      (mark, words) = (.neutral, one ? "workspace is not known to be the commit's" : "workspaces are not known to be the commit's")
    case "submodules": (mark, words) = (.neutral, one ? "submodule was not compared" : "submodules were not compared")
    default: (mark, words) = (.neutral, "\(of)\(quoted(reason.why))")
    }
    var places = reason.places.map { "\(quoted($0.path)) (\($0.count))" }
    if reason.placesLeftOut > 0 { places.append("\(reason.placesLeftOut) more") }
    return Line(
      mark: mark, name: "", text: "\(reason.count) \(words)" + (places.isEmpty ? "" : ", in \(places.joined(separator: ", "))"))
  }

  private static func vouched(_ answer: Answer) -> [Line] {
    var lines = answer.vouched.compactMap { one -> Line? in
      var line = Mark?.none
      var parts = one.steps.map { step -> String in
        switch step.name {
        case "contradicted":
          line = .error
          return "\(step.count) contradicted"
        case "signed": return "\(step.count) signed by the registry"
        case "published": return "\(step.count) published by the registry"
        case "git-commit": return "\(step.count) at the git commit that the lockfile names"
        case "locked": return "\(step.count) locked by the lockfile alone"
        case "none":
          line = line ?? .neutral
          return "\(step.count) with nothing that vouches"
        default:
          line = line ?? .neutral
          return "\(step.count) \(quoted(step.name))"
        }
      }
      if one.stepsLeftOut > 0 { parts.append("\(one.stepsLeftOut) more words") }
      guard !parts.isEmpty else { return nil }
      return Line(
        mark: line ?? mark(ofManager: one.manager), name: "\(Shown.plain(one.manager)) packages",
        text: parts.joined(separator: " · "))
    }
    if answer.managersLeftOut > 0 {
      lines.append(Line(mark: .neutral, name: "", text: "and \(answer.managersLeftOut) more package managers"))
    }
    return lines
  }

  /// Neutral for a manager that this version does not know.
  private static func mark(ofManager name: String) -> Mark? { ["npm", "cargo", "swift"].contains(name) ? nil : .neutral }

  /// A name of another's, so that it is not taken for a word of the app.
  private static func quoted(_ text: String) -> String { Shown.inQuotes(Shown.plain(text, max: 60)) }

  private static func short(_ commit: String) -> String { Shown.plain(String(commit.prefix(12))) }

  private static func many(_ count: UInt64, _ one: String, _ more: String) -> String { "\(count) \(count == 1 ? one : more)" }
}
