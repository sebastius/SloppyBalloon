// A panel of glass that slides in over the conversation from one side: the channels from the
// left, the people in a channel from the right. The conversation stays in sight under it.
import SwiftUI

extension View {
    func drawer<D: View>(
        _ shown: Binding<Bool>, edge: HorizontalEdge, width: CGFloat = 340, @ViewBuilder content: @escaping () -> D
    ) -> some View {
        modifier(Drawer(shown: shown, edge: edge, width: width, panel: content))
    }
}

struct Drawer<D: View>: ViewModifier {
    @Binding var shown: Bool
    let edge: HorizontalEdge
    let width: CGFloat
    let panel: () -> D
    /// how far the panel is pulled out of sight now, while a finger moves it
    @State private var pulled: CGFloat = 0

    private var sign: CGFloat { edge == .leading ? -1 : 1 }
    private var side: Alignment { edge == .leading ? .leading : .trailing }

    func body(content: Content) -> some View {
        content.overlay {
            GeometryReader { geo in
                let w = min(width, geo.size.width - 48)
                ZStack(alignment: side) {
                    if shown {
                        // a tap beside the panel closes it
                        Color.black.opacity(0.15)
                            .ignoresSafeArea()
                            .onTapGesture { close() }
                            .transition(.opacity)
                        panel()
                            .frame(width: w)
                            .frame(maxHeight: .infinity)
                            .modifier(Glass(shape: RoundedRectangle(cornerRadius: 32, style: .continuous)))
                            .padding(8)
                            .offset(x: pulled)
                            // alongside the list's own scrolling: a sideways swipe moves the
                            // panel with the finger, far enough and it goes
                            .simultaneousGesture(
                                DragGesture(minimumDistance: 12)
                                    .onChanged { g in
                                        let dx = g.translation.width, dy = g.translation.height
                                        guard abs(dx) > abs(dy) else { return }
                                        // only out of sight, not further in
                                        pulled = sign < 0 ? min(0, dx) : max(0, dx)
                                    }
                                    .onEnded { g in
                                        let gone = g.translation.width * sign > w / 3
                                            || g.predictedEndTranslation.width * sign > w / 2
                                        if gone && abs(g.translation.width) > abs(g.translation.height) {
                                            close()
                                        } else {
                                            withAnimation(.snappy) { pulled = 0 }
                                        }
                                    })
                            .transition(.move(edge: edge == .leading ? .leading : .trailing).combined(with: .opacity))
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: side)
            }
        }
    }

    private func close() {
        withAnimation(.snappy) {
            shown = false
            pulled = 0
        }
    }
}

/// The heading of a panel: its title, and what can be done there.
struct DrawerHeader<Actions: View>: View {
    let title: String
    @ViewBuilder let actions: () -> Actions

    var body: some View {
        HStack(spacing: 14) {
            Text(title).font(.title3.weight(.semibold)).lineLimit(1)
            Spacer()
            actions()
        }
        .padding(.horizontal, 20)
        .padding(.top, 18)
        .padding(.bottom, 6)
    }
}

extension View {
    /// A menu shown as its icon only: on the Mac (Catalyst) a menu is otherwise a button with
    /// a frame and an arrow.
    func plainMenu() -> some View {
        menuIndicator(.hidden).buttonStyle(.borderless)
    }
}
