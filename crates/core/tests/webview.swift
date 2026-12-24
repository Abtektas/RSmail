// Loads mail documents in WebKit, one after the other, and prints the text
// that each sends (render/frame.js). Used by frame_text.rs.
// stdin: a JSON array of [html, query]; stdout: a JSON array of [text, whether
// some text is hidden], or null for a document that sent none.
import WebKit

final class Loader: NSObject, WKScriptMessageHandler, WKNavigationDelegate {
    let view: WKWebView
    var pages: [[String]]
    var texts: [Any] = []

    init(_ pages: [[String]]) {
        self.pages = pages
        view = WKWebView(frame: CGRect(x: 0, y: 0, width: 640, height: 120))
        super.init()
        view.appearance = NSAppearance(named: .aqua)
        let listen = "addEventListener('message', e => { webkit.messageHandlers.text.postMessage(e.data.h ?? [e.data.text, e.data.hidden]) })"
        view.configuration.userContentController.addUserScript(
            WKUserScript(source: listen, injectionTime: .atDocumentStart, forMainFrameOnly: true))
        view.configuration.userContentController.add(self, name: "text")
        view.navigationDelegate = self
    }

    func next() {
        guard !pages.isEmpty else {
            let json = try! JSONSerialization.data(withJSONObject: texts)
            FileHandle.standardOutput.write(json)
            exit(0)
        }
        let page = pages.removeFirst()
        view.frame.size.height = 120
        view.loadHTMLString(page[0], baseURL: URL(string: "https://mail.example/1.html?" + page[1]))
    }

    func answer(_ text: Any) {
        texts.append(text)
        next()
    }

    func userContentController(_: WKUserContentController, didReceive message: WKScriptMessage) {
        // Like the window, which gives the frame the height it asks for.
        if let height = message.body as? Double {
            view.frame.size.height = min(height, 5000)
        } else {
            answer(message.body)
        }
    }

    func webView(_: WKWebView, didFinish _: WKNavigation!) {
        let count = texts.count
        DispatchQueue.main.asyncAfter(deadline: .now() + 5) {
            if self.texts.count == count { self.answer(NSNull()) }
        }
    }
}

let input = FileHandle.standardInput.readDataToEndOfFile()
let loader = Loader(try! JSONSerialization.jsonObject(with: input) as! [[String]])
NSApplication.shared.setActivationPolicy(.prohibited)
loader.next()
NSApplication.shared.run()
