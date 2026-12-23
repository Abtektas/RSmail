// The C interface of Roligmail to Apple's on-device language features. The Rust
// side is `src/lib.rs`; both must agree on the numbers and signatures here.
//
// `@_weakLinked` lets the app start on a macOS without these libraries. The
// `#available` checks below keep the code from using them there.

@_weakLinked import _Concurrency
import Foundation
@_weakLinked import FoundationModels
import NaturalLanguage
@_weakLinked import Translation

/// Result codes, shared with `src/lib.rs`.
private enum Code {
    static let ok: Int32 = 0
    static let notInstalled: Int32 = 1
    static let unsupported: Int32 = 2
    static let cancelled: Int32 = 3
    static let failed: Int32 = 4
    static let off: Int32 = 5
    static let loading: Int32 = 6
}

/// UTF-8 text owned by the Rust caller.
public typealias Bytes = UnsafePointer<UInt8>

/// Hands one text to Rust, which copies it before it returns.
public typealias Emit = @convention(c) (UnsafeMutableRawPointer?, Bytes?, Int) -> Void

private func string(_ bytes: Bytes?, _ count: Int) -> String {
    String(decoding: UnsafeBufferPointer(start: bytes, count: count), as: UTF8.self)
}

private func emit(_ text: String, _ context: UnsafeMutableRawPointer?, _ to: Emit) {
    var text = text
    text.withUTF8 { to(context, $0.baseAddress, $0.count) }
}

/// The result of one call, set once: by the work, or by a cancel.
private final class Job: @unchecked Sendable {
    private let lock = NSLock()
    private let done = DispatchSemaphore(value: 0)
    private var result: (code: Int32, texts: [String])?
    private var stop: (() -> Void)?

    func finish(_ code: Int32, _ texts: [String] = []) {
        lock.lock()
        let first = result == nil
        if first { result = (code, texts) }
        lock.unlock()
        if first { done.signal() }
    }

    /// Runs `stop` when the job is cancelled, at once if it already is.
    func onCancel(_ stop: @escaping () -> Void) {
        lock.lock()
        let cancelled = result != nil
        if !cancelled { self.stop = stop }
        lock.unlock()
        if cancelled { stop() }
    }

    func cancel() {
        // All at once: after the signal, `wait` drops `stop`.
        lock.lock()
        let first = result == nil
        if first { result = (Code.cancelled, []) }
        let stop = self.stop
        self.stop = nil
        lock.unlock()
        if first { done.signal() }
        stop?()
    }

    func wait() -> (code: Int32, texts: [String]) {
        done.wait()
        lock.lock()
        defer { lock.unlock() }
        stop = nil
        return result ?? (Code.failed, [])
    }
}

/// Starts `work` for `job` from the main queue and waits for the result.
///
/// Apple's language services answer through the main queue. When nothing runs
/// it, they never answer and never fail: so a call from the main thread, or in
/// a process without a main loop, fails here instead of hanging.
@available(macOS 26.0, *)
private func run(
    _ job: Job, _ work: @escaping @Sendable () async -> (Int32, [String])
) -> (code: Int32, texts: [String]) {
    if Thread.isMainThread { return (Code.failed, []) }
    let started = DispatchSemaphore(value: 0)
    DispatchQueue.main.async {
        started.signal()
        let task = Task.detached {
            let (code, texts) = await work()
            job.finish(code, texts)
        }
        job.onCancel { task.cancel() }
    }
    DispatchQueue.global().async {
        if started.wait(timeout: .now() + 10) == .timedOut { job.finish(Code.failed) }
    }
    return job.wait()
}

@_cdecl("roligmail_job_new")
public func jobNew() -> UnsafeMutableRawPointer {
    Unmanaged.passRetained(Job()).toOpaque()
}

@_cdecl("roligmail_job_cancel")
public func jobCancel(_ job: UnsafeMutableRawPointer) {
    Unmanaged<Job>.fromOpaque(job).takeUnretainedValue().cancel()
}

@_cdecl("roligmail_job_free")
public func jobFree(_ job: UnsafeMutableRawPointer) {
    Unmanaged<Job>.fromOpaque(job).release()
}

/// Blocks. Not for the main thread. `ok` when both languages are on this Mac.
@_cdecl("roligmail_availability")
public func availability(
    _ source: Bytes?, _ sourceCount: Int, _ target: Bytes?, _ targetCount: Int
) -> Int32 {
    // `LanguageAvailability` is older, but a session without a view is not.
    guard #available(macOS 26.0, *) else { return Code.unsupported }
    let source = Locale.Language(identifier: string(source, sourceCount))
    let target = Locale.Language(identifier: string(target, targetCount))
    return run(Job()) { (await status(source, target), []) }.code
}

/// Blocks. Not for the main thread. On `ok`, calls `to` once per text, in order.
@_cdecl("roligmail_translate")
public func translate(
    _ job: UnsafeMutableRawPointer,
    _ texts: UnsafePointer<Bytes?>?, _ counts: UnsafePointer<Int>?, _ count: Int,
    _ source: Bytes?, _ sourceCount: Int, _ target: Bytes?, _ targetCount: Int,
    _ context: UnsafeMutableRawPointer?, _ to: Emit
) -> Int32 {
    guard #available(macOS 26.0, *) else { return Code.unsupported }
    let job = Unmanaged<Job>.fromOpaque(job).takeUnretainedValue()
    let source = Locale.Language(identifier: string(source, sourceCount))
    let target = Locale.Language(identifier: string(target, targetCount))
    let texts = (0..<count).map { string(texts?[$0], counts?[$0] ?? 0) }
    let result = run(job) { await translated(texts, source, target) }
    if result.code == Code.ok {
        for text in result.texts { emit(text, context, to) }
    }
    return result.code
}

@available(macOS 26.0, *)
private func status(_ source: Locale.Language, _ target: Locale.Language) async -> Int32 {
    switch await LanguageAvailability().status(from: source, to: target) {
    case .installed: return Code.ok
    case .supported: return Code.notInstalled
    case .unsupported: return Code.unsupported
    @unknown default: return Code.unsupported
    }
}

@available(macOS 26.0, *)
private func translated(
    _ texts: [String], _ source: Locale.Language, _ target: Locale.Language
) async -> (Int32, [String]) {
    let code = await status(source, target)
    if code != Code.ok { return (code, []) }
    if Task.isCancelled { return (Code.cancelled, []) }
    let session = TranslationSession(installedSource: source, target: target)
    do {
        return try await withTaskCancellationHandler {
            var out: [String] = []
            for part in parts(texts) {
                if Task.isCancelled { return (Code.cancelled, []) }
                guard let answers = try await translated(part, session) else {
                    return (Code.failed, [])
                }
                out += answers
            }
            return (Code.ok, out)
        } onCancel: {
            session.cancel()
        }
    } catch TranslationError.notInstalled {
        return (Code.notInstalled, [])
    } catch TranslationError.alreadyCancelled {
        return (Code.cancelled, [])
    } catch {
        return (Task.isCancelled ? Code.cancelled : Code.failed, [])
    }
}

/// Splits `texts` into small requests. A cancel ends our call at once, but
/// macOS still finishes the request it has, and every later translation waits
/// for that: measured 0.4 s after 16 sentences and 2.6 s after 96. Requests of
/// 16 cost about 7 % of the speed of one large request.
private func parts(_ texts: [String]) -> [ArraySlice<String>] {
    var out: [ArraySlice<String>] = []
    var start = 0
    var size = 0
    for (i, text) in texts.enumerated() {
        if i > start, i - start == 16 || size + text.utf8.count > 2000 {
            out.append(texts[start..<i])
            start = i
            size = 0
        }
        size += text.utf8.count
    }
    if start < texts.count { out.append(texts[start...]) }
    return out
}

/// One request; `nil` when an answer is missing.
@available(macOS 26.0, *)
private func translated(
    _ texts: ArraySlice<String>, _ session: TranslationSession
) async throws -> [String]? {
    // The answers come in no promised order, so each carries its index.
    let batch = texts.enumerated().map {
        TranslationSession.Request(sourceText: $1, clientIdentifier: String($0))
    }
    var out = [String?](repeating: nil, count: texts.count)
    for answer in try await session.translations(from: batch) {
        guard let i = answer.clientIdentifier.flatMap(Int.init), out.indices.contains(i)
        else { return nil }
        out[i] = answer.targetText
    }
    let complete = out.compactMap { $0 }
    return complete.count == texts.count ? complete : nil
}

/// Calls `to` with the code of the most likely language and returns how
/// likely it is, or returns 0 when there is no answer.
@_cdecl("roligmail_language")
public func language(
    _ text: Bytes?, _ count: Int, _ context: UnsafeMutableRawPointer?, _ to: Emit
) -> Double {
    let recognizer = NLLanguageRecognizer()
    recognizer.processString(string(text, count))
    guard let best = recognizer.languageHypotheses(withMaximum: 1).first else { return 0 }
    emit(best.key.rawValue, context, to)
    return best.value
}

/// `ok` when Apple's on-device model can be used now, `off` when Apple
/// Intelligence is off, `loading` when its model is not there yet.
@_cdecl("roligmail_model_state")
public func modelState() -> Int32 {
    guard #available(macOS 26.0, *) else { return Code.unsupported }
    return modelStatus()
}

/// Blocks. Not for the main thread. On `ok`, calls `to` once with the summary.
@_cdecl("roligmail_summarize")
public func summarize(
    _ job: UnsafeMutableRawPointer,
    _ instructions: Bytes?, _ instructionsCount: Int,
    _ answer: Bytes?, _ answerCount: Int,
    _ mail: Bytes?, _ mailCount: Int,
    _ context: UnsafeMutableRawPointer?, _ to: Emit
) -> Int32 {
    guard #available(macOS 26.0, *) else { return Code.unsupported }
    let job = Unmanaged<Job>.fromOpaque(job).takeUnretainedValue()
    let instructions = string(instructions, instructionsCount)
    let answer = string(answer, answerCount)
    let mail = string(mail, mailCount)
    let result = run(job) { await summary(of: mail, instructions, answer) }
    if result.code == Code.ok, let text = result.texts.first { emit(text, context, to) }
    return result.code
}

@available(macOS 26.0, *)
private func modelStatus() -> Int32 {
    switch SystemLanguageModel.default.availability {
    case .available: return Code.ok
    case .unavailable(.deviceNotEligible): return Code.unsupported
    case .unavailable(.appleIntelligenceNotEnabled): return Code.off
    case .unavailable: return Code.loading
    @unknown default: return Code.unsupported
    }
}

/// Always the model on this Mac, never Private Cloud Compute. It gets no
/// tools. Asking for the sender in a field of its own keeps the model from
/// mixing up who wrote and who is written about.
@available(macOS 26.0, *)
private func summary(
    of mail: String, _ instructions: String, _ description: String
) async -> (Int32, [String]) {
    let code = modelStatus()
    if code != Code.ok { return (code, []) }
    if Task.isCancelled { return (Code.cancelled, []) }
    let text = DynamicGenerationSchema(type: String.self)
    let overview = DynamicGenerationSchema(
        name: "Overview",
        properties: [
            .init(
                name: "sender", description: "The company or person who wrote the mail",
                schema: text),
            .init(name: "summary", description: description, schema: text),
        ])
    do {
        let schema = try GenerationSchema(root: overview, dependencies: [])
        let session = LanguageModelSession(
            model: SystemLanguageModel.default, instructions: instructions)
        let answer = try await session.respond(
            to: mail, schema: schema,
            options: GenerationOptions(sampling: .greedy, maximumResponseTokens: 500))
        if Task.isCancelled { return (Code.cancelled, []) }
        return (Code.ok, [try answer.content.value(String.self, forProperty: "summary")])
    } catch {
        // Also when the model refuses the mail. The reason is not passed on:
        // it could quote the mail.
        return (Task.isCancelled ? Code.cancelled : Code.failed, [])
    }
}
