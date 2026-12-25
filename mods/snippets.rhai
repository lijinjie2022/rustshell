// name: 文本片段
// author: lijinjie2022
// description: 在任何输入框里打 ;d ;t ;dt 就展开成日期、时间、日期加时间
// permissions: keyboard

expand ";d" { today() }
expand ";t" { time() }
expand ";dt" { now() }
