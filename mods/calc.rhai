// name: 计算器
// author: lijinjie2022
// description: 标准 / 科学 / 程序员三种计算器：点按钮、敲键盘或小键盘都行，= 把结果复制到剪贴板
// permissions: clipboard
//
// RustShell 的模组窗口 API 示例：window 声明窗口，col/row/label/field/button 摆放内容，on_click 说明按钮
// 被点之后做什么。窗口内容每次绘制都会重跑一遍，所以状态放在模组自己的数据文件里（save / load），不靠变量。
//
// 三个窗口共用一个键盘：按钮的文字就是它认的键，所以小键盘 0-9、* / - + . 和回车都能用。
// 按钮的第二个词是深浅：数字键 val()、功能键 key()、当前进制 acc()，跟 Windows 计算器一样分开层次。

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

// 按钮的三种深浅：数字、功能、当前进制
fn val(t) {
    button(t, "num")
}

fn key(t) {
    button(t, "fn")
}

fn acc(t) {
    button(t, "accent")
}

// 程序员模式下面那四行：同一个数在四种进制里的写法
fn line(name, b) {
    if dec() == "" { name + " —" } else { name + " " + fmt_base(dec(), b) }
}

// 四种进制那四行：标题能点（换进制），数值靠右，占这一行剩下的宽度
fn base_row(name, b) {
    row([
        button(name, if base() == b { "accent" } else { "fn" }),
        wide(5, label(if dec() == "" { "—" } else { fmt_base(dec(), b) }, "right")),
    ])
}

fn tabs() {
    // 当前模式那个 tab 高亮，跟 Windows 计算器一样一眼看出在哪个模式
    let m = load("mode", "std");
    row([button("标准", if m == "std" { "accent" } else { "fn" }), button("科学", if m == "sci" { "accent" } else { "fn" }), button("程序", if m == "prog" { "accent" } else { "fn" })])
}

fn digits() {
    [
        row([val("7"), val("8"), val("9"), key("÷")]),
        row([val("4"), val("5"), val("6"), key("×")]),
        row([val("1"), val("2"), val("3"), key("−")]),
    ]
}

fn body_std() {
    // the order the Windows calculator uses: an edit row on top, then 7-4-1 down the left, the operators in the right
    // column, 0 under AC and = along the bottom
    let out = [tabs(), field(num())];
    out.push(row([key("%"), key("("), key(")"), key("←")]));
    for r in digits() { out.push(r) }
    out.push(row([key("AC"), val("0"), val("."), key("+")]));
    out.push(row([acc("=")]));
    col(out)
}

fn body_sci() {
    let out = [tabs(), field(num())];
    out.push(row([key("sin"), key("cos"), key("tan"), key("π"), key("e")]));
    out.push(row([key("ln"), key("log"), key("√"), key("^"), key("exp")]));
    out.push(row([key("("), key(")"), key("%"), key("←"), key("AC")]));
    for r in digits() { out.push(r) }
    out.push(row([val("0"), val("."), key("+")]));
    out.push(row([acc("=")]));
    col(out)
}

fn body_prog() {
    // 按 Windows 计算器的程序员模式：最上面是 HEX/DEC/OCT/BIN 四行（点标题换进制，数值靠右），
    // 然后是位运算、编辑键，再是 A-F 十六进制数字和数字键并排，最后一行 ( ) ± 0 . =
    let out = [tabs(), field(num())];
    out.push(base_row("HEX", "16"));
    out.push(base_row("DEC", "10"));
    out.push(base_row("OCT", "8"));
    out.push(base_row("BIN", "2"));
    out.push(row([key("<<"), key(">>"), key("&"), key("|"), key("~"), key("^")]));
    out.push(row([key("↑"), key("%"), key("CE"), key("AC"), key("←"), key("÷")]));
    out.push(row([val("A"), val("B"), val("7"), val("8"), val("9"), key("×")]));
    out.push(row([val("C"), val("D"), val("4"), val("5"), val("6"), key("−")]));
    out.push(row([val("E"), val("F"), val("1"), val("2"), val("3"), key("+")]));
    out.push(row([key("("), key(")"), key("±"), val("0"), val("."), acc("=")]));
    col(out)
}

// 三个窗口各是一个模式的键盘，尺寸按各自模式来。名字里带模式：所以「计算器」这个名字没有窗口，
// 落到底下的 command "计算器" 上 —— 顶栏搜索、Dock 图标、--show 都会打开上次那个模式，
// 不会出现 tab 高亮着「程序」而下面还是标准键盘的情况。
window "计算器 标准" 300 500 {
    body_std()
}

window "计算器 科学" 340 660 {
    body_sci()
}

window "计算器 程序" 380 700 {
    body_prog()
}

// 三选一：把另外两个收起来，再打开要的那个
on_click "标准" {
    save("mode", "std");
    hide("计算器 科学");
    hide("计算器 程序");
    show("计算器 标准")
}

on_click "科学" {
    save("mode", "sci");
    hide("计算器 标准");
    hide("计算器 程序");
    show("计算器 科学")
}

on_click "程序" {
    save("mode", "prog");
    hide("计算器 标准");
    hide("计算器 科学");
    show("计算器 程序")
}

// 打开上次用的那一个
fn open_last() {
    let m = load("mode", "std");
    if m == "sci" { show("计算器 科学") } else if m == "prog" { show("计算器 程序") } else { show("计算器 标准") }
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

// 上一次运算符在哪个字上：CE 和 ± 都要从那儿切
fn last_op(e) {
    let i = e.len;
    while i > 0 {
        i -= 1;
        let c = e.sub_string(i, 1);
        if c == "+" || c == "%" || c == "&" || c == "|" || c == "^" { return i }
        if c == "×" || c == "÷" || c == "−" || c == "<" || c == ">" { return i }
        if c == "-" && i > 0 { return i }
    }
    -1
}

// ↑：把上次的结果调回输入框（按当前进制）
on_click "↑" {
    if dec() != "" { put(fmt_base(dec(), base())) }
}

// CE：只清掉正在输入的这个数，运算符和前面留着
on_click "CE" {
    let e = expr();
    let i = last_op(e);
    if i >= 0 { put(e.sub_string(0, i + 1)) } else { put("") }
}

// ±：给正在输入的这个数换正负号
on_click "±" {
    let e = expr();
    if e == "" {
        put("−")
    } else {
        let i = last_op(e);
        let head = if i >= 0 { e.sub_string(0, i + 1) } else { "" };
        let tail = if i >= 0 { e.sub_string(i + 1, e.len - i - 1) } else { e };
        if tail == "" {
            put(head + "−")
        } else if tail.sub_string(0, 1) == "−" || tail.sub_string(0, 1) == "-" {
            put(head + tail.sub_string(1, tail.len - 1))
        } else {
            put(head + "−" + tail)
        }
    }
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
