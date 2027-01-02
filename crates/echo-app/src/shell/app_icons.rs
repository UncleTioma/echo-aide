//! Picture ids of the bar's app buttons. A new list of buttons arrives on every window switch;
//! an icon that did not change keeps its id and decoded picture, so the bar does not rebuild its
//! icon layers (new surfaces, restarted pointer and press animations).

use std::collections::HashMap;
use std::sync::Arc;

use echo_gfx::Image;
use echo_platform::icons::IconBitmap;
use echo_ui::ImageId;

#[derive(Default)]
pub struct Held(Vec<(Arc<IconBitmap>, ImageId)>);

impl Held {
    pub fn adopt(&mut self, bitmap: Arc<IconBitmap>, id: ImageId) {
        self.0.push((bitmap, id));
    }

    /// Replaces the app pictures in `images` with `icons`; one id per button, in their order.
    pub fn update(
        &mut self,
        images: &mut HashMap<ImageId, Image>,
        icons: Vec<Option<Arc<IconBitmap>>>,
        next: &mut u32,
    ) -> Vec<Option<ImageId>> {
        let mut old: Vec<_> = self.0.drain(..).filter_map(|(b, id)| Some((b, id, images.remove(&id)?))).collect();
        icons
            .into_iter()
            .map(|icon| {
                let bitmap = icon?;
                // Two buttons may share an icon; each still has an id of its own.
                let kept = old.iter().position(|(b, ..)| Arc::ptr_eq(b, &bitmap) || *b == bitmap);
                let (id, image) = match kept {
                    Some(at) => {
                        let (_, id, image) = old.swap_remove(at);
                        (id, image)
                    }
                    None => {
                        let id = ImageId(*next);
                        *next = next.wrapping_add(1);
                        (id, Image::from_pbgra(bitmap.width, bitmap.height, bitmap.bgra.clone()))
                    }
                };
                images.insert(id, image);
                self.0.push((bitmap, id));
                Some(id)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn icon(v: u8) -> Option<Arc<IconBitmap>> {
        Some(Arc::new(IconBitmap { width: 2, height: 2, bgra: vec![v; 16] }))
    }

    #[test]
    fn unchanged_icons_keep_their_id_and_picture() {
        let (mut held, mut images, mut next) = (Held::default(), HashMap::new(), 0);
        let (a, b) = (icon(1), icon(2));
        let first = held.update(&mut images, vec![a.clone(), None, b.clone()], &mut next);
        let picture = images[&first[0].unwrap()].clone();
        // Reordered, one decoded anew with the same pixels, one button gone.
        let second = held.update(&mut images, vec![icon(2), a.clone()], &mut next);
        assert_eq!(second, [first[2], first[0]]);
        assert!(images[&second[1].unwrap()].same(&picture));
        assert_eq!((images.len(), next), (2, 2));
        let third = held.update(&mut images, vec![a.clone(), a.clone(), icon(3)], &mut next);
        assert_eq!(third[0], first[0]);
        assert_ne!(third[1], third[0], "a shared icon still has two ids");
        assert_eq!((images.len(), next), (3, 4));

        let extra = icon(9).unwrap();
        let adopted = ImageId(99);
        images.insert(adopted, Image::from_pbgra(extra.width, extra.height, extra.bgra.clone()));
        held.adopt(extra.clone(), adopted);
        let fourth = held.update(&mut images, vec![a, Some(extra)], &mut next);
        assert_eq!(fourth[1], Some(adopted));
    }
}
