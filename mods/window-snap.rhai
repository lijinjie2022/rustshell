// name: 窗口吸附
// author: lijinjie2022
// description: Win+Alt+方向键把当前窗口贴到左半屏、右半屏、全屏，或最小化
// permissions: windows

hotkey "Win+Alt+Left" {
    let w = active();
    if type_of(w) != "()" { w.snap("left") }
}

hotkey "Win+Alt+Right" {
    let w = active();
    if type_of(w) != "()" { w.snap("right") }
}

hotkey "Win+Alt+Up" {
    let w = active();
    if type_of(w) != "()" { w.snap("full") }
}

hotkey "Win+Alt+Down" {
    let w = active();
    if type_of(w) != "()" { w.minimize() }
}
