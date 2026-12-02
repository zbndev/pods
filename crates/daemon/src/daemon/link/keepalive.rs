//! Publishes the sink serial separately from requests that replace the microphone source.

use super::Driver;

impl Driver {
    pub(super) fn publish_keepalive(&self) {
        let target = self.policy.mic_keepalive();
        self.outlets.keepalive.send_if_modified(|current| {
            if *current == target {
                return false;
            }
            *current = target;
            true
        });
    }
}
