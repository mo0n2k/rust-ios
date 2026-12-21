/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `GKFriendRequestComposeViewController`.
//!
//! Game Center friend requests can't work offline. Creating one gives nil,
//! so apps that present it simply show nothing.

use crate::frameworks::foundation::NSUInteger;
use crate::objc::{id, nil, objc_classes, ClassExports, NSZonePtr};

pub const CLASSES: ClassExports = objc_classes! {

(env, this, _cmd);

@implementation GKFriendRequestComposeViewController: UIViewController

+ (id)allocWithZone:(NSZonePtr)_zone {
    log!("GKFriendRequestComposeViewController: Game Center is offline, returning nil");
    nil
}

+ (NSUInteger)maxNumberOfRecipients {
    0
}

@end

};
