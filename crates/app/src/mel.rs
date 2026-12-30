//! Whisper's log-mel spectrogram on one thread. candle's own version starts
//! threads, which a browser worker cannot; this one gives the same numbers
//! (same window, FFT and scaling, after whisper.cpp) and runs everywhere.

const N_FFT: usize = 400;
const HOP: usize = 160;

fn fft(inp: &[f32]) -> Vec<f32> {
    let n = inp.len();
    if n == 1 {
        return vec![inp[0], 0.0];
    }
    if n % 2 == 1 {
        return dft(inp);
    }
    let even: Vec<f32> = inp.iter().step_by(2).copied().collect();
    let odd: Vec<f32> = inp.iter().skip(1).step_by(2).copied().collect();
    let (e, o) = (fft(&even), fft(&odd));
    let mut out = vec![0.0; n * 2];
    for k in 0..n / 2 {
        let theta = 2.0 * std::f32::consts::PI * k as f32 / n as f32;
        let (re, im) = (theta.cos(), -theta.sin());
        let (ro, io) = (o[2 * k], o[2 * k + 1]);
        out[2 * k] = e[2 * k] + re * ro - im * io;
        out[2 * k + 1] = e[2 * k + 1] + re * io + im * ro;
        out[2 * (k + n / 2)] = e[2 * k] - re * ro + im * io;
        out[2 * (k + n / 2) + 1] = e[2 * k + 1] - re * io - im * ro;
    }
    out
}

fn dft(inp: &[f32]) -> Vec<f32> {
    let n = inp.len();
    let mut out = Vec::with_capacity(2 * n);
    for k in 0..n {
        let (mut re, mut im) = (0.0f32, 0.0f32);
        for (j, &x) in inp.iter().enumerate() {
            let a = 2.0 * std::f32::consts::PI * k as f32 * j as f32 / n as f32;
            re += x * a.cos();
            im -= x * a.sin();
        }
        out.push(re);
        out.push(im);
    }
    out
}

/// Same output as `candle_transformers::models::whisper::audio::pcm_to_mel`.
pub fn pcm_to_mel(n_mel: usize, samples: &[f32], filters: &[f32]) -> Vec<f32> {
    let hann: Vec<f32> = (0..N_FFT).map(|i| 0.5 * (1.0 - (2.0 * std::f32::consts::PI * i as f32 / N_FFT as f32).cos())).collect();
    let pad = 100 * 30 / 2;
    let mut n_len = samples.len() / HOP;
    if !n_len.is_multiple_of(pad) {
        n_len = (n_len / pad + 1) * pad;
    }
    let n_len = n_len + pad;
    let mut padded = samples.to_vec();
    padded.resize(n_len * HOP, 0.0);
    let n_fft = 1 + N_FFT / 2;
    let n_samples = padded.len();
    let end = (n_samples / HOP + 1).min(n_len);
    let mut mel = vec![0.0f32; n_len * n_mel];
    let mut fft_in = vec![0.0f32; N_FFT];
    for i in 0..end {
        let offset = i * HOP;
        let take = N_FFT.min(n_samples - offset);
        for j in 0..take {
            fft_in[j] = hann[j] * padded[offset + j];
        }
        fft_in[take..].fill(0.0);
        let mut f = fft(&fft_in);
        for j in 0..N_FFT {
            f[j] = f[2 * j] * f[2 * j] + f[2 * j + 1] * f[2 * j + 1];
        }
        for j in 1..N_FFT / 2 {
            let v = f[N_FFT - j];
            f[j] += v;
        }
        for j in 0..n_mel {
            let mut sum = 0.0f32;
            for k in 0..n_fft {
                sum += f[k] * filters[j * n_fft + k];
            }
            mel[j * n_len + i] = sum.max(1e-10).log10();
        }
    }
    let mmax = mel.iter().copied().fold(f32::MIN, f32::max) - 8.0;
    for m in mel.iter_mut() {
        *m = m.max(mmax) / 4.0 + 1.0;
    }
    mel
}

#[cfg(test)]
mod tests {
    #[test]
    fn same_as_candle() {
        let cfg: candle_transformers::models::whisper::Config =
            serde_json::from_str(include_str!("../assets/whisper/config-tiny.json")).unwrap();
        let filters = super::super::stt::mel_filters_for_test();
        let pcm: Vec<f32> = (0..16_000 * 3).map(|i| ((i as f32) * 0.05).sin() * 0.3 + ((i * 7919 % 101) as f32 / 1000.0)).collect();
        let a = candle_transformers::models::whisper::audio::pcm_to_mel(&cfg, &pcm, &filters);
        let b = super::pcm_to_mel(cfg.num_mel_bins, &pcm, &filters);
        assert_eq!(a.len(), b.len());
        let worst = a.iter().zip(&b).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max);
        assert!(worst < 1e-3, "differs by {worst}");
    }
}
