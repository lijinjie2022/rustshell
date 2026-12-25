// name: 系统监视
// author: lijinjie2022
// description: 顶栏显示 CPU 和内存占用，超过阈值加感叹号；Win+Shift+M 弹出详情
// permissions: system

// 占用超过这个百分数就在药丸后面加一个感叹号：想要别的阈值改这一行
let warn = 85;

widget "系统监视" 5.sec {
    let c = cpu();
    let m = ram();
    let t = `CPU ${c}% · 内存 ${m}%`;
    if c >= warn || m >= warn { t += " !" }
    t
}

hotkey "Win+Shift+M" {
    say("系统状态", `CPU ${cpu()}%  内存 ${ram()}%`)
}
