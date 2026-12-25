// name: 计算器
// author: lijinjie2022
// description: 标准 / 科学 / 程序员三种计算器：点按钮、敲键盘或小键盘都行，= 把结果复制到剪贴板
// permissions: clipboard
//
// RustShell 的模组窗口 API 示例：window 声明窗口，col/row/label/field/button 摆放内容，on_click 说明按钮
// 被点之后做什么。窗口内容每次绘制都会重跑一遍，所以状态放在模组自己的数据文件里（save / load），不靠变量。
//
// 三个窗口共用一个键盘：按钮的文字就是它认的键，所以小键盘 0-9、* / - + . 和回车都能用。

fn expr() {
    load("expr", "")
}

fn put(s) {
    save("expr", s)
}

fn add(s) {
    put(expr() + s)
}

fn dec() {
    load("dec", "")
}

fn base() {
    load("base", "16")
}

fn back() {
    let e = expr();
    if e.len > 0 { put(e.sub_string(0, e.len - 1)) }
}

fn num() {
    if expr() == "" { "0" } else { expr() }
}

// 程序员模式下面那两行：同一个数在四种进制里的写法
fn line(name, b) {
    if dec() == "" { name + " —" } else { name + " " + fmt_base(dec(), b) }
}

fn tabs() {
    row([button("标准"), button("科学"), button("程序")])
}

fn digits() {
    [
        row([button("7"), button("8"), button("9"), button("÷")]),
        row([button("4"), button("5"), button("6"), button("×")]),
        row([button("1"), button("2"), button("3"), button("−")]),
    ]
}

fn body_std() {
    // the order the Windows calculator uses: an edit row on top, then 7-4-1 down the left, the operators in the right
    // column, 0 under AC and = along the bottom
    let out = [tabs(), field(num())];
    out.push(row([button("%"), button("("), button(")"), button("←")]));
    for r in digits() { out.push(r) }
    out.push(row([button("AC"), button("0"), button("."), button("+")]));
    out.push(row([button("=")]));
    col(out)
}

fn body_sci() {
    let out = [tabs(), field(num())];
    out.push(row([button("sin"), button("cos"), button("tan"), button("π"), button("e")]));
    out.push(row([button("ln"), button("log"), button("√"), button("^"), button("exp")]));
    out.push(row([button("("), button(")"), button("%"), button("←"), button("AC")]));
    for r in digits() { out.push(r) }
    out.push(row([button("0"), button("."), button("+")]));
    out.push(row([button("=")]));
    col(out)
}

fn body_prog() {
    let out = [tabs(), row([button("HEX"), button("DEC"), button("OCT"), button("BIN")]), field(num())];
    out.push(label(line("HEX", 16) + "    " + line("OCT", 8)));
    out.push(label(line("DEC", 10) + "    " + line("BIN", 2)));
    out.push(row([button("<<"), button(">>"), button("&"), button("|"), button("~"), button("^")]));
    out.push(row([button("A"), button("B"), button("C"), button("D"), button("E"), button("F")]));
    out.push(row([button("("), button(")"), button("%"), button("←"), button("AC")]));
    for r in digits() { out.push(r) }
    out.push(row([button("0"), button("."), button("+")]));
    out.push(row([button("=")]));
    col(out)
}

window "计算器" 300 500 {
    body_std()
}

window "计算器 科学" 340 660 {
    body_sci()
}

window "计算器 程序" 380 780 {
    body_prog()
}

// 三选一：把另外两个收起来，再打开要的那个
on_click "标准" {
    save("mode", "std");
    hide("计算器 科学");
    hide("计算器 程序");
    show("计算器")
}

on_click "科学" {
    save("mode", "sci");
    hide("计算器");
    hide("计算器 程序");
    show("计算器 科学")
}

on_click "程序" {
    save("mode", "prog");
    hide("计算器");
    hide("计算器 科学");
    show("计算器 程序")
}

// Alt+C 打开上次用的那一个
fn open_last() {
    let m = load("mode", "std");
    if m == "sci" { show("计算器 科学") } else if m == "prog" { show("计算器 程序") } else { show("计算器") }
}

hotkey "Alt+C" {
    open_last()
}

command "计算器" {
    open_last()
}

// = 之后：标准/科学按小数算，程序员按当前进制算整数，再把结果摆成四种进制
on_click "=" {
    if load("mode", "std") == "prog" {
        let b = base();
        let d = calc_prog(expr(), b);
        if d != "" {
            save("dec", d);
            let s = fmt_base(d, b);
            put(s);
            copy(s)
        }
    } else {
        let r = calc(expr());
        if r != "" {
            put(r);
            save("dec", "");
            copy(r)
        }
    }
}

on_click "HEX" {
    save("base", "16");
    put("")
}

on_click "DEC" {
    save("base", "10");
    put("")
}

on_click "OCT" {
    save("base", "8");
    put("")
}

on_click "BIN" {
    save("base", "2");
    put("")
}

on_click "AC" {
    put("")
}

on_click "←" {
    back()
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

on_click "%" {
    add("%")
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

// 科学模式：函数都带左括号，按完直接接数字
on_click "sin" {
    add("sin(")
}

on_click "cos" {
    add("cos(")
}

on_click "tan" {
    add("tan(")
}

on_click "ln" {
    add("ln(")
}

on_click "log" {
    add("log(")
}

on_click "exp" {
    add("exp(")
}

on_click "√" {
    add("√(")
}

on_click "π" {
    add("π")
}

on_click "e" {
    add("e")
}

on_click "^" {
    add("^")
}

// 程序员模式：A-F 是十六进制数字，其余是位运算
on_click "A" {
    add("A")
}

on_click "B" {
    add("B")
}

on_click "C" {
    add("C")
}

on_click "D" {
    add("D")
}

on_click "E" {
    add("E")
}

on_click "F" {
    add("F")
}

on_click "&" {
    add("&")
}

on_click "|" {
    add("|")
}

on_click "~" {
    add("~")
}

on_click "<<" {
    add("<<")
}

on_click ">>" {
    add(">>")
}
