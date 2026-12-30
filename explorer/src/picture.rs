//! The name of the picture of a file. Nutfinder uses the same source when it makes the pictures.

/// From the path, size and time, so a changed file loses its old picture. `ticks`: hundreds of nanoseconds since 1970
pub fn name(path: &str, size: u64, ticks: u64) -> String {
    let hash = |start: u64| {
        let text = path.to_lowercase();
        let bytes = text.bytes().chain(size.to_le_bytes()).chain(ticks.to_le_bytes());
        bytes.fold(start, |sum, b| (sum ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
    };
    format!("{:016x}{:016x}.ico", hash(0xcbf2_9ce4_8422_2325), hash(0x6c62_272e_07bb_0142))
}

/// The folder of the pictures, next to the folders of the versions of the library
pub const FOLDER: &str = "pictures";
/// For a file without a picture
pub const PLAIN: &str = "plain.ico";

#[cfg(test)]
mod tests {
    use super::name;

    #[test]
    fn a_changed_file_has_another_picture() {
        let one = name(r"C:\Parts\Nut.stl", 5, 10);
        assert_eq!(one, name(r"c:\parts\nut.STL", 5, 10));
        for other in [name(r"C:\Parts\Nut.stl", 6, 10), name(r"C:\Parts\Nut.stl", 5, 11), name(r"C:\Parts\Nut2.stl", 5, 10)] {
            assert_ne!(one, other);
        }
    }
}
