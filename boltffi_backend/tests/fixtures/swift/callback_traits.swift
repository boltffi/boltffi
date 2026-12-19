final class DoublingListener: Listener {
    func onValue(value: UInt32) -> UInt32 {
        value * 2
    }
}

func checkCallbackTraits() {
    install(listener: DoublingListener())
}
