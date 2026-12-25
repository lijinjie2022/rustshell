// name: 计算器
// author: lijinjie2022
// description: 自己画的窗口计算器：点按钮或直接敲键盘，= 把结果复制到剪贴板
// permissions: clipboard
//
// RustShell 的模组窗口 API 示例：window 声明一个窗口，col/row/label/field/button 摆放内容，
// on_click 说明按钮被点之后做什么。窗口内容每次绘制都会重跑一遍，所以状态放在模组自己的
// 数据文件里（save / load），不靠变量。

fn expr() {
    load("expr", "")
}

fn put(s) {
    save("expr", s)
}

fn add(s) {
    put(expr() + s)
}

fn back() {
    let e = expr();
    if e.len > 0 { put(e.sub_string(0, e.len - 1)) }
}

// the expression as the buttons read it (12÷3): calc() takes ÷ × − as well as / * -
window "计算器" 300 470 {
    col([
        field(if expr() == "" { "0" } else { expr() }),
        row([button("7"), button("8"), button("9"), button("÷")]),
        row([button("4"), button("5"), button("6"), button("×")]),
        row([button("1"), button("2"), button("3"), button("−")]),
        row([button("C"), button("0"), button("="), button("+")]),
        row([button("("), button(")"), button("."), button("←")]),
    ])
}

hotkey "Alt+C" {
    show("计算器")
}

command "计算器" {
    show("计算器")
}

on_click "C" {
    put("")
}

on_click "←" {
    back()
}

on_click "=" {
    let r = calc(expr());
    if r != "" {
        put(r);
        copy(r)
    }
}

on_click "÷" {
    add("÷")
}

on_click "×" {
    add("×")
}

on_click "−" {
    add("−")
}

on_click "+" {
    add("+")
}

on_click "(" {
    add("(")
}

on_click ")" {
    add(")")
}

on_click "." {
    add(".")
}

on_click "0" {
    add("0")
}

on_click "1" {
    add("1")
}

on_click "2" {
    add("2")
}

on_click "3" {
    add("3")
}

on_click "4" {
    add("4")
}

on_click "5" {
    add("5")
}

on_click "6" {
    add("6")
}

on_click "7" {
    add("7")
}

on_click "8" {
    add("8")
}

on_click "9" {
    add("9")
}
