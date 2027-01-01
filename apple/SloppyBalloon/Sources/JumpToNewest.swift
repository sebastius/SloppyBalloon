// The button back to the newest messages, for the text and the comic alike: it comes when the
// user has read back more than a screen.
import SwiftUI

struct JumpButton: View {
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Image(systemName: "chevron.down")
                .font(.body.weight(.semibold))
                .frame(width: 44, height: 44)
                .contentShape(Circle())
        }
        .buttonStyle(.plain)
        .modifier(Glass(shape: Circle()))
        .keyboardShortcut(.downArrow, modifiers: .command)
        .accessibilityLabel(tr("Jump to the newest messages"))
        .padding(12)
        .transition(.scale.combined(with: .opacity))
    }
}

extension View {
    /// Whether the end of the scrolled content (this view) is more than a screen below the
    /// scroll view of height, in its coordinate space.
    func farFromEnd(_ space: String, _ height: CGFloat, _ far: Binding<Bool>) -> some View {
        onGeometryChange(for: Bool.self) { g in
            height > 0 && g.frame(in: .named(space)).maxY > height * 2
        } action: { far.wrappedValue = $0 }
    }
}

/// Scroll to id at the bottom, and again once the rows on the way are measured (a lazy stack
/// guesses the height of rows it has not drawn).
@MainActor func scrollToEnd(_ proxy: ScrollViewProxy, _ id: String) {
    Task {
        for wait in [0, 100, 250] {
            try? await Task.sleep(for: .milliseconds(wait))
            proxy.scrollTo(id, anchor: .bottom)
        }
    }
}
