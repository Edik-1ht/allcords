({
    // Built into the Allcords engine by tools/build_nightcord.py (inserted in the
    // plugin registry). The official Allcords account: a local, read-only DM pinned
    // at the top of the DM list. Nothing here is sent to Discord.
    name: "AllcordsOfficial",
    description: "The official Allcords account: a local DM with the welcome guide. Nothing is sent to Discord.",
    authors: [{ name: "Solo", id: 0n }],
    required: true,
    startAt: "WebpackReady",
    dependencies: ["MessageEventsAPI"],

    BOT: "1577111991091200001",
    CHANNEL: "1577111991091200002",
    MESSAGE: "1581098257612800003",
    LOGO: "{{png:allcords-logo-64.png}}",
    SEEN: "allcords_official_opened_v1",
    BIO: "Official Allcords account. Welcome guide and news, stored on your PC only.",

    CONTENT: [
        "# Welcome to Allcords",
        "Allcords is your multi-account Discord client: up to **30 profiles**, each with its own session, one click apart (**Ctrl + Shift + K** to switch).",
        "",
        "**Allcords Plugins are now on for this account.** Every plugin starts **off** except **Saved Messages**, so nothing changes until you choose.",
        "",
        "## Where to start",
        "- **User Settings → Allcords → Plugins**: hundreds of plugins. Turn on only what you want.",
        "- **Themes**: apply a theme or write your own QuickCSS.",
        "- **Saved Messages**: a private DM in your list. Notes and media stay on your PC.",
        "- **User Plugins**: drop a `.js` file into `%LOCALAPPDATA%\\Allcords\\plugins` (**Vérifier** / **Open Folder** buttons).",
        "",
        "## Good to know",
        "- Plugins run locally, for this account only. Your other profiles are not affected.",
        "- Some plugins use outside services (AI, uploads, translation): read their description before turning them on.",
        "- Modified clients go against Discord's Terms of Service. Use at your own risk.",
        "",
        "Made by **Solo** (@y04i)."
    ].join("\n"),

    patches: [
        {
            find: '"dm-quick-launcher"===',
            replacement: {
                match: /privateChannelIds:([^,]+)(?=,listRef:)/,
                replace: "privateChannelIds:$self.injectDm($1)"
            }
        }
    ],

    injectDm(ids) {
        if (!Array.isArray(ids)) return ids;
        return [this.CHANNEL, ...ids.filter(id => id !== this.CHANNEL)];
    },

    // --- Records ------------------------------------------------------------------

    user() {
        if (this._user) return this._user;
        const self = this;
        const raw = {
            id: this.BOT, username: "allcords", discriminator: "0000",
            globalName: "Allcords", global_name: "Allcords", avatar: "allcords",
            bot: true, system: false, verified: true,
            // Verified app + verified bot developer.
            public_flags: (1 << 16) | (1 << 17), publicFlags: (1 << 16) | (1 << 17), flags: (1 << 16) | (1 << 17)
        };
        try {
            const User = Vencord.Webpack.Common.UserStore.getCurrentUser()?.constructor;
            if (User) {
                const u = new User(raw);
                u.isVerifiedBot = () => true;
                u.isBot = () => true;
                u.isSystemUser = () => false;
                u.isOfficialSystem = () => false;
                u.getAvatarURL = () => self.LOGO;
                u.getAvatarSource = () => ({ uri: self.LOGO });
                u.getBannerURL = () => null;
                u.getAvatarDecorationURL = () => null;
                u.hasUniqueUsername = () => true;
                this._user = u;
                return u;
            }
        } catch (e) { }
        return { ...raw, getAvatarURL: () => self.LOGO, isVerifiedBot: () => true, isBot: () => true, hasUniqueUsername: () => true, toString: () => `<@${self.BOT}>` };
    },

    channel() {
        if (this._channel) return this._channel;
        const user = this.user();
        const raw = { id: this.CHANNEL, type: 1, recipients: [user], rawRecipients: [user], last_message_id: this.MESSAGE, is_spam: false, is_message_request: false };
        try {
            const create = Vencord.Webpack.findByCode(".GUILD_TEXT]", "fromServer)");
            const c = create && create(raw);
            if (c) {
                c.isSystemDM = () => false;
                c.isDM = () => true;
                c.isPrivate = () => true;
                c.getRecipientId = () => this.BOT;
                this._channel = c;
                return c;
            }
        } catch (e) { }
        return raw;
    },

    messages() {
        const raw = {
            id: this.MESSAGE, channel_id: this.CHANNEL,
            author: { id: this.BOT, username: "allcords", discriminator: "0000", global_name: "Allcords", avatar: "allcords", bot: true, public_flags: (1 << 16) | (1 << 17) },
            content: this.CONTENT, timestamp: "2026-12-12T00:00:00.000Z", edited_timestamp: null,
            tts: false, mention_everyone: false, mentions: [], mention_roles: [], attachments: [], embeds: [],
            pinned: false, type: 0, flags: 0
        };
        try {
            const create = Vencord.Webpack.findByCode(".createFromServer(", ".isBlockedForMessage", "messageReference:");
            if (create) return [create(raw)];
        } catch (e) { }
        return [raw];
    },

    // --- Showing the DM -------------------------------------------------------------

    refresh() {
        const { FluxDispatcher } = Vencord.Webpack.Common;
        try { FluxDispatcher.dispatch({ type: "CHANNEL_CREATE", channel: this.channel() }); } catch (e) { }
        for (const name of ["ChannelStore", "PrivateChannelSortStore", "UserStore"]) {
            try { Vencord.Webpack.findStore(name)?.emitChange(); } catch (e) { }
        }
    },

    load() {
        const { FluxDispatcher } = Vencord.Webpack.Common;
        this.refresh();
        try {
            FluxDispatcher.dispatch({
                type: "LOAD_MESSAGES_SUCCESS", channelId: this.CHANNEL, messages: this.messages(),
                isBefore: false, isAfter: false, hasMoreBefore: false, hasMoreAfter: false, limit: 50
            });
        } catch (e) { }
    },

    onBeforeMessageSend(channelId) {
        if (channelId !== this.CHANNEL) return;
        try {
            const { Toasts } = Vencord.Webpack.Common;
            Toasts.show({ message: "This is the official Allcords account: it can't receive messages.", type: Toasts.Type.MESSAGE, id: Toasts.genId() });
        } catch (e) { }
        return { cancel: true };
    },

    flux: {
        CONNECTION_OPEN() { Vencord.Plugins.plugins.AllcordsOfficial.ready(); },
        POST_CONNECTION_OPEN() { Vencord.Plugins.plugins.AllcordsOfficial.refresh(); },
        CONNECTION_RESUMED() { Vencord.Plugins.plugins.AllcordsOfficial.refresh(); },
        CHANNEL_SELECT(event) {
            const self = Vencord.Plugins.plugins.AllcordsOfficial;
            if (event?.channelId === self.CHANNEL) setTimeout(() => self.load(), 0);
        }
    },

    // First time on this account: open the official DM once.
    ready() {
        this.refresh();
        setTimeout(() => this.refresh(), 500);
        try {
            if (localStorage.getItem(this.SEEN)) return;
            localStorage.setItem(this.SEEN, String(Date.now()));
            setTimeout(() => {
                try { Vencord.Webpack.Common.NavigationRouter.transitionTo(`/channels/@me/${this.CHANNEL}`); } catch (e) { }
            }, 1500);
        } catch (e) { }
    },

    // --- Store hooks (restored on stop) ------------------------------------------

    wrap(target, key, make) {
        if (!target || typeof target[key] !== "function") return;
        const original = target[key];
        target[key] = make(original);
        (this._undo ||= []).push(() => { target[key] = original; });
    },

    start() {
        const self = this;
        const { UserStore, ChannelStore } = Vencord.Webpack.Common;
        const CH = this.CHANNEL, BOT = this.BOT;
        const idOf = v => typeof v === "string" ? v : v?.id ?? v?.channelId ?? v?.userId;
        const withDm = list => {
            if (!Array.isArray(list)) return list;
            const rest = list.filter(v => idOf(v) !== CH);
            return [typeof list[0] === "string" || !list.length ? CH : self.channel(), ...rest];
        };

        this.wrap(UserStore, "getUser", f => function (id) { return id === BOT ? self.user() : f.apply(this, arguments); });
        this.wrap(UserStore, "getUsers", f => function () { return { ...(f.apply(this, arguments) || {}), [BOT]: self.user() }; });

        this.wrap(ChannelStore, "getChannel", f => function (id) { return id === CH ? self.channel() : f.apply(this, arguments); });
        this.wrap(ChannelStore, "getBasicChannel", f => function (id) { return id === CH ? self.channel() : f.apply(this, arguments); });
        this.wrap(ChannelStore, "hasChannel", f => function (id) { return id === CH || f.apply(this, arguments); });
        this.wrap(ChannelStore, "getPrivateChannels", f => function () { return { ...(f.apply(this, arguments) || {}), [CH]: self.channel() }; });
        this.wrap(ChannelStore, "getMutablePrivateChannels", f => function () { return { ...(f.apply(this, arguments) || {}), [CH]: self.channel() }; });
        this.wrap(ChannelStore, "getSortedPrivateChannels", f => function () { return withDm(f.apply(this, arguments) || []); });
        this.wrap(ChannelStore, "getDMFromUserId", f => function (id) { return id === BOT ? CH : f.apply(this, arguments); });
        this.wrap(ChannelStore, "getDMChannelFromUserId", f => function (id) { return id === BOT ? self.channel() : f.apply(this, arguments); });
        this.wrap(ChannelStore, "getDMUserIds", f => function () { const r = f.apply(this, arguments) || []; return Array.isArray(r) && !r.includes(BOT) ? [BOT, ...r] : r; });
        this.wrap(ChannelStore, "getMutableDMsByUserIds", f => function () { return { ...(f.apply(this, arguments) || {}), [BOT]: CH }; });

        const sort = Vencord.Webpack.findStore("PrivateChannelSortStore");
        for (const key of ["getPrivateChannelIds", "getSortedPrivateChannelIds", "getSortedPrivateChannels"])
            this.wrap(sort, key, f => function () { return withDm(f.apply(this, arguments)); });

        try {
            const avatars = Vencord.Webpack.findByProps("getUserAvatarURL");
            this.wrap(avatars, "getUserAvatarURL", f => function (user) { return idOf(user) === BOT ? self.LOGO : f.apply(this, arguments); });
        } catch (e) { }

        try {
            const relations = Vencord.Webpack.findStore("RelationshipStore");
            this.wrap(relations, "isBlocked", f => function (id) { return id === BOT ? false : f.apply(this, arguments); });
        } catch (e) { }

        try {
            const profiles = Vencord.Webpack.findStore("UserProfileStore");
            const since = new Date("2026-12-01T00:00:00.000Z");
            this.wrap(profiles, "getUserProfile", f => function (id) {
                if (id !== BOT) return f.apply(this, arguments);
                return { user: self.user(), bio: self.BIO, connectedAccounts: [], premiumSince: null, premiumType: null, accentColor: 0, banner: null, themeColors: null, profileSince: since, badges: [] };
            });
            this.wrap(profiles, "isFetchingProfile", f => function (id) { return id === BOT ? false : f.apply(this, arguments); });
            this.wrap(profiles, "getUserProfileFetchStatus", f => function (id) { return id === BOT ? "SUCCESS" : f.apply(this, arguments); });
        } catch (e) { }

        try {
            const actions = Vencord.Webpack.findByProps("fetchMessages", "deleteMessage");
            this.wrap(actions, "fetchMessages", f => function (args) { return args?.channelId === CH ? (self.load(), Promise.resolve()) : f.apply(this, arguments); });
            this.wrap(actions, "deleteMessage", f => function (channelId) { return channelId === CH ? Promise.resolve() : f.apply(this, arguments); });
        } catch (e) { }

        // Nothing about this DM ever reaches Discord's API.
        try {
            const rest = Vencord.Webpack.findByProps("get", "post", "put", "del");
            const fake = body => {
                const p = Promise.resolve({ ok: true, status: 200, body, text: JSON.stringify(body), headers: {} });
                for (const m of ["query", "send", "set", "type", "accept", "timeout", "retry", "redirects", "on", "ok", "end"])
                    p[m] = cb => { if (m === "end" && typeof cb === "function") try { cb(null, { ok: true, status: 200, body }); } catch (e) { } return p; };
                return p;
            };
            const ours = req => { const url = typeof req === "string" ? req : req?.url; return !!url && (url.includes(CH) || url.includes(BOT)); };
            this.wrap(rest, "get", f => function (req) {
                if (!ours(req)) return f.apply(this, arguments);
                const url = typeof req === "string" ? req : req.url;
                if (url.includes("messages")) return fake([]);
                if (url.includes("profile")) return fake({ user: { id: BOT, username: "allcords", global_name: "Allcords", bot: true }, user_profile: { bio: self.BIO }, connected_accounts: [], mutual_guilds: [], badges: [] });
                return fake({});
            });
            for (const key of ["post", "put", "patch", "del", "delete"])
                this.wrap(rest, key, f => function (req) { return ours(req) ? fake({}) : f.apply(this, arguments); });
        } catch (e) { }

        this.refresh();
        setTimeout(() => this.refresh(), 300);
        setTimeout(() => this.refresh(), 1500);
        try { if (Vencord.Webpack.Common.UserStore.getCurrentUser()) this.ready(); } catch (e) { }
        try { if (Vencord.Webpack.Common.SelectedChannelStore.getChannelId() === CH) this.load(); } catch (e) { }
    },

    stop() {
        (this._undo || []).forEach(undo => { try { undo(); } catch (e) { } });
        this._undo = [];
    }
})
