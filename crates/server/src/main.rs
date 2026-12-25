// 蜂鸟二进制薄入口：实际逻辑已收敛到 hummingbird 库（lib.rs），便于跨平台集成测试复用。
fn main() {
    hummingbird::run_cli();
}
