use super::*;
use devices::Input;
use serde::Deserialize;

#[derive(Deserialize)]
pub(super) struct Settings {
    video: Option<Video>,
    audio: Option<Audio>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Video {
    device_id: String,
    width: usize,
    height: usize,
    frame_rate: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Audio {
    device_id: String,
    sample_rate: usize,
    channel_count: usize,
}

impl Settings {
    pub fn parse(json: &str, kinds: &[PermissionKind], hd: bool) -> io::Result<Self> {
        let settings: Self = serde_json::from_str(json)?;
        let (max_width, max_height) = if hd { (1280, 720) } else { (640, 360) };
        if settings.video.is_some() != kinds.contains(&PermissionKind::Camera)
            || settings.audio.is_some() != kinds.contains(&PermissionKind::Microphone)
            || settings.video.as_ref().is_some_and(|v| {
                !(2..=max_width).contains(&v.width)
                    || v.width % 2 != 0
                    || !(2..=max_height).contains(&v.height)
                    || v.height % 2 != 0
                    || !(1..=30).contains(&v.frame_rate)
            })
            || settings.audio.as_ref().is_some_and(|a| {
                !(8000..=48000).contains(&a.sample_rate)
                    || a.sample_rate % 50 != 0
                    || !(1..=2).contains(&a.channel_count)
            })
        {
            return Err(io::Error::other("Unsupported capture format."));
        }
        Ok(settings)
    }

    pub fn open(
        &self,
        devices: &Devices,
        origin: &WebOrigin,
        kind: PermissionKind,
    ) -> io::Result<(u8, usize, Child)> {
        match kind {
            PermissionKind::Camera => {
                let v = self.video.as_ref().unwrap();
                let Input::Camera(index) = devices.resolve(origin, kind, &v.device_id)? else {
                    unreachable!()
                };
                Ok((
                    b'V',
                    v.width * v.height * 3 / 2,
                    device_process(&mut v.camera(*index))?,
                ))
            }
            PermissionKind::Microphone => {
                let a = self.audio.as_ref().unwrap();
                let input = devices.resolve(origin, kind, &a.device_id)?;
                Ok((
                    b'A',
                    a.sample_rate / 50 * a.channel_count * size_of::<i16>(),
                    a.microphone(input)?,
                ))
            }
            _ => Err(io::Error::other("Invalid capture device.")),
        }
    }
}

impl Video {
    fn camera(&self, index: u32) -> Command {
        let mut cmd = Command::new("ffmpeg");
        cmd.args(["-nostdin", "-loglevel", "error"]);
        #[cfg(not(test))]
        cmd.args(["-f", "v4l2", "-i", &format!("/dev/video{index}")]);
        #[cfg(test)]
        {
            let color = if index == 2 { "red" } else { "blue" };
            cmd.args([
                "-re",
                "-f",
                "lavfi",
                "-i",
                &format!("color={color}:s=640x480:r=30"),
            ]);
        }
        let (w, h, fps) = (self.width, self.height, self.frame_rate);
        cmd.args([
            "-vf",
            &format!("fps={fps},scale={w}:{h}:force_original_aspect_ratio=decrease:force_divisible_by=2,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,setsar=1"),
            "-pix_fmt", "yuv420p", "-f", "rawvideo", "pipe:1",
        ]);
        cmd
    }
}

impl Audio {
    #[cfg(not(test))]
    fn microphone(&self, input: &Input) -> io::Result<Child> {
        let rate = format!("--rate={}", self.sample_rate);
        let channels = format!("--channels={}", self.channel_count);
        if !matches!(input, Input::PipeWire(_)) {
            let mut cmd = Command::new("parec");
            cmd.args([
                "--raw",
                &rate,
                "--format=s16le",
                &channels,
                "--latency-msec=40",
                "--client-name=Canopy",
            ]);
            if let Input::Pulse(name) = input {
                cmd.arg(format!("--device={name}"));
            }
            match device_process(&mut cmd) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                result => return result,
            }
        }
        let mut cmd = Command::new("pw-cat");
        cmd.args([
            "--record",
            "--raw",
            &rate,
            "--format=s16",
            &channels,
            "--latency=40ms",
        ]);
        match input {
            Input::PipeWire(serial) => cmd.arg(format!("--target={serial}")),
            Input::Pulse(name) => cmd.arg(format!("--target={name}")),
            _ => &mut cmd,
        };
        device_process(cmd.arg("-"))
    }

    #[cfg(test)]
    fn microphone(&self, input: &Input) -> io::Result<Child> {
        let frequency = if matches!(input, Input::DefaultMic) {
            440
        } else {
            880
        };
        device_process(Command::new("ffmpeg").args([
            "-nostdin",
            "-loglevel",
            "error",
            "-re",
            "-f",
            "lavfi",
            "-i",
            &format!(
                "sine=frequency={frequency}:sample_rate={}",
                self.sample_rate
            ),
            "-ac",
            &self.channel_count.to_string(),
            "-f",
            "s16le",
            "pipe:1",
        ]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rejects_invalid_formats_and_mismatched_permission_kinds() {
        let camera = [PermissionKind::Camera];
        let mic = [PermissionKind::Microphone];
        let mut request =
            json!({"video":{"width":640,"height":360,"frameRate":24,"deviceId":"id"}});
        assert!(Settings::parse(&request.to_string(), &camera, false).is_ok());
        assert!(Settings::parse(&request.to_string(), &mic, false).is_err());
        let hd =
            json!({"video":{"width":1280,"height":720,"frameRate":30,"deviceId":"id"}}).to_string();
        assert!(Settings::parse(&hd, &camera, true).is_ok());
        assert!(Settings::parse(&hd, &camera, false).is_err());
        for width in [json!(-1), json!(319), json!(4096), json!("320,other")] {
            request["video"]["width"] = width;
            assert!(Settings::parse(&request.to_string(), &camera, false).is_err());
        }
        for rate in [0, 44101, 96000] {
            let audio = json!({"audio":{"deviceId":"id","sampleRate":rate,"channelCount":1}});
            assert!(Settings::parse(&audio.to_string(), &mic, false).is_err());
        }
    }
}
