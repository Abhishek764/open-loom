use openloom_core::motion::{Spring, SpringParams};

fn run(params: SpringParams, seconds: f32) -> (Spring, f32) {
    let mut s = Spring::at(0.0);
    let mut peak = 0.0f32;
    let dt = 0.016;
    let steps = (seconds / dt).round() as usize;
    for _ in 0..steps {
        s.step(1.0, params, dt);
        peak = peak.max(s.x);
    }
    (s, peak)
}

#[test]
fn critically_damped_spring_settles_within_its_response_time() {
    // Analytic step response for damping ratio 1: e(t) = (1 + wt) e^(-wt), w = 2*pi/response.
    // At t = response that is 7.28 * e^(-6.28) ~= 1.4 % of the distance left.
    let (s, peak) = run(
        SpringParams {
            response: 0.5,
            damping_ratio: 1.0,
        },
        0.5,
    );
    assert!((1.0 - s.x).abs() < 0.03, "x = {}", s.x);
    assert!(peak <= 1.001, "critically damped spring overshot to {peak}");
}

#[test]
fn underdamped_spring_overshoots() {
    // Damping ratio 0.5 overshoots by e^(-pi*z/sqrt(1-z^2)) ~= 16 %.
    let (_, peak) = run(
        SpringParams {
            response: 0.4,
            damping_ratio: 0.5,
        },
        1.0,
    );
    assert!(peak > 1.10 && peak < 1.22, "peak = {peak}");
}

#[test]
fn very_fast_spring_stays_stable_at_frame_step() {
    let (s, peak) = run(
        SpringParams {
            response: 0.05,
            damping_ratio: 1.0,
        },
        1.0,
    );
    assert!((1.0 - s.x).abs() < 1e-3, "x = {}", s.x);
    assert!(peak < 1.05, "peak = {peak}");
}
