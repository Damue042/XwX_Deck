// WebKit's default CryptoKey serializer reads a separate OS master key, even
// when Deck's API credentials already use private files. Supply the profile-owned
// key from a private file; fresh profiles never query the Keychain.
// SPI contracts: WebKit/WebKit Source/WebKit/UIProcess/API/Cocoa/
// _WKWebsiteDataStoreDelegate.h and WKNavigationDelegatePrivate.h.
#import <Foundation/Foundation.h>
#import <UserNotifications/UserNotifications.h>
#import <WebKit/WebKit.h>
#import <objc/message.h>
#import <objc/runtime.h>
#import <stdatomic.h>
static _Atomic(size_t) keyRequests = 0;
size_t deck_webcrypto_requests(void) { return atomic_load(&keyRequests); }

@interface DeckWebCryptoDelegate : NSObject <WKNavigationDelegate>
@property(nonatomic, strong) NSData *key;
// Wry owns its delegate while the view is live. Its page-load closure retains
// the view, so retaining it here would create view -> proxy -> delegate -> view.
@property(nonatomic, weak) id original;
@end
@implementation DeckWebCryptoDelegate
- (BOOL)respondsToSelector:(SEL)selector {
    return [super respondsToSelector:selector] || [self.original respondsToSelector:selector];
}
- (id)forwardingTargetForSelector:(SEL)selector { return self.original; }
- (NSData *)_webCryptoMasterKeyForWebView:(WKWebView *)view { atomic_fetch_add(&keyRequests, 1); return self.key; }
- (void)webCryptoMasterKey:(void (^)(NSData *))completionHandler { atomic_fetch_add(&keyRequests, 1); completionHandler(self.key); }
@end

// Tauri calls this on the main thread before any page can serialize a key.
// An empty NSData explicitly fails CryptoKey operations when migration failed;
// nil would make WebKit fall back to the Keychain and open another dialog.
void deck_install_webcrypto_key(void *pointer, const unsigned char *key, size_t length) {
    WKWebView *view = (__bridge WKWebView *)pointer;
    DeckWebCryptoDelegate *navigation = objc_getAssociatedObject(view, @selector(_webCryptoMasterKeyForWebView:));
    if (!navigation) {
        navigation = [DeckWebCryptoDelegate new];
        objc_setAssociatedObject(view, @selector(_webCryptoMasterKeyForWebView:), navigation, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    }
    if (view.navigationDelegate != navigation) navigation.original = view.navigationDelegate;
    navigation.key = [NSData dataWithBytes:key length:length];
    view.navigationDelegate = navigation;
    // macOS 15+ also uses the store delegate for worker CryptoKey operations.
    WKWebsiteDataStore *store = view.configuration.websiteDataStore;
    SEL selector = NSSelectorFromString(@"_setDelegate:");
    if ([store respondsToSelector:selector]) {
        DeckWebCryptoDelegate *delegate = [DeckWebCryptoDelegate new];
        delegate.key = navigation.key;
        objc_setAssociatedObject(store, @selector(webCryptoMasterKey:), delegate, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
        ((void (*)(id, SEL, id))objc_msgSend)(store, selector, delegate);
    }
}

typedef void (*DeckNotificationCallback)(const char *action);
static DeckNotificationCallback g_notification_callback = NULL;

@interface DeckNotificationDelegate : NSObject <UNUserNotificationCenterDelegate>
@end

@implementation DeckNotificationDelegate
- (void)userNotificationCenter:(UNUserNotificationCenter *)center
       willPresentNotification:(UNNotification *)notification
         withCompletionHandler:(void (^)(UNNotificationPresentationOptions options))completionHandler {
    (void)center;
    (void)notification;
    completionHandler(UNNotificationPresentationOptionBanner | UNNotificationPresentationOptionList | UNNotificationPresentationOptionSound);
}

- (void)userNotificationCenter:(UNUserNotificationCenter *)center
didReceiveNotificationResponse:(UNNotificationResponse *)response
         withCompletionHandler:(void (^)(void))completionHandler {
    (void)center;
    NSString *actionId = response.actionIdentifier;
    DeckNotificationCallback cb = g_notification_callback;
    if (cb != NULL) {
        if ([actionId isEqualToString:@"disable-preserve-official-login"]) {
            cb("disable-preserve-official-login");
        } else if (![actionId isEqualToString:UNNotificationDismissActionIdentifier]) {
            cb("open");
        }
    }
    completionHandler();
}
@end

static DeckNotificationDelegate *g_notification_delegate = nil;
static NSString *const kOfficialQuotaNotificationId = @"xwx-official-quota-exhausted";
static NSString *const kOfficialQuotaCategoryId = @"XWX_OFFICIAL_QUOTA_EXHAUSTED";

static BOOL deck_has_bundle_identity(void) {
    return [[NSBundle mainBundle] bundleIdentifier] != nil;
}

void deck_macos_init_notifications(DeckNotificationCallback callback) {
    g_notification_callback = callback;
    if (!deck_has_bundle_identity()) return;
    @try {
        if (!g_notification_delegate) {
            g_notification_delegate = [DeckNotificationDelegate new];
        }
        UNUserNotificationCenter *center = [UNUserNotificationCenter currentNotificationCenter];
        center.delegate = g_notification_delegate;
    } @catch (NSException *ignored) {
        (void)ignored;
    }
}

int deck_macos_notify_official_quota(
    const char *title,
    const char *body,
    const char *disable_label,
    const char *open_label
) {
    if (!title || !body || !disable_label || !open_label || !deck_has_bundle_identity()) {
        return 0;
    }
    NSString *nsTitle = [NSString stringWithUTF8String:title];
    NSString *nsBody = [NSString stringWithUTF8String:body];
    NSString *nsDisable = [NSString stringWithUTF8String:disable_label];
    NSString *nsOpen = [NSString stringWithUTF8String:open_label];
    if (!nsTitle || !nsBody || !nsDisable || !nsOpen) return 0;

    @try {
        UNUserNotificationCenter *center = [UNUserNotificationCenter currentNotificationCenter];
        if (!g_notification_delegate) {
            g_notification_delegate = [DeckNotificationDelegate new];
        }
        center.delegate = g_notification_delegate;

        BOOL hasActions = ([nsDisable length] > 0 && [nsOpen length] > 0);
        if (hasActions) {
            UNNotificationAction *disableAction = [UNNotificationAction
                actionWithIdentifier:@"disable-preserve-official-login"
                               title:nsDisable
                             options:UNNotificationActionOptionNone];
            UNNotificationAction *openAction = [UNNotificationAction
                actionWithIdentifier:@"open"
                               title:nsOpen
                             options:UNNotificationActionOptionForeground];
            UNNotificationCategory *category = [UNNotificationCategory
                categoryWithIdentifier:kOfficialQuotaCategoryId
                               actions:@[disableAction, openAction]
                     intentIdentifiers:@[]
                               options:UNNotificationCategoryOptionCustomDismissAction];
            [center setNotificationCategories:[NSSet setWithObject:category]];
        }

        [center requestAuthorizationWithOptions:(UNAuthorizationOptionAlert | UNAuthorizationOptionSound)
                              completionHandler:^(BOOL granted, NSError *error) {
            (void)error;
            if (!granted) return;
            UNMutableNotificationContent *content = [UNMutableNotificationContent new];
            content.title = nsTitle;
            content.body = nsBody;
            content.sound = [UNNotificationSound defaultSound];
            if (hasActions) {
                content.categoryIdentifier = kOfficialQuotaCategoryId;
            }
            UNNotificationRequest *request = [UNNotificationRequest
                requestWithIdentifier:kOfficialQuotaNotificationId
                              content:content
                              trigger:nil];
            [center addNotificationRequest:request withCompletionHandler:nil];
        }];
        return 1;
    } @catch (NSException *ignored) {
        (void)ignored;
        return 0;
    }
}

void deck_macos_clear_official_quota_notification(void) {
    if (!deck_has_bundle_identity()) return;
    @try {
        UNUserNotificationCenter *center = [UNUserNotificationCenter currentNotificationCenter];
        NSArray<NSString *> *ids = @[kOfficialQuotaNotificationId];
        [center removeDeliveredNotificationsWithIdentifiers:ids];
        [center removePendingNotificationRequestsWithIdentifiers:ids];
    } @catch (NSException *ignored) {
        (void)ignored;
    }
}
