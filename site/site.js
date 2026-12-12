// Gologah site: language switch, theme switch, live GitHub star count,
// active-user count and download buttons that follow the latest release.
// The page is complete in English without this script; everything here
// only enhances it.
(function () {
	"use strict";

	var root = document.documentElement;
	var THEME_KEY = "gologah-theme";
	var LANG_KEY = "gologah-lang";
	var RTL = { fa: true, ar: true };

	function store(key, value) {
		try {
			if (value === undefined) return localStorage.getItem(key);
			localStorage.setItem(key, value);
		} catch (e) { }
		return null;
	}

	// ---------- Language ----------
	//
	// Strings live in i18n/<code>.js. English is read from the page itself,
	// so the HTML stays the single source for it. Elements opt in with:
	//   data-i18n="key"            text content
	//   data-i18n-html="key"       content with inline markup (links, <em>)
	//   data-i18n-attr="attr:key"  attributes, separated by ";"

	var english = null;   // key -> English string, collected once
	var strings = {};     // key -> string in the current language
	var request = 0;      // ignores a slow response after a newer switch

	function collectEnglish() {
		english = {};
		document.querySelectorAll("[data-i18n]").forEach(function (el) {
			english[el.dataset.i18n] = el.textContent;
		});
		document.querySelectorAll("[data-i18n-html]").forEach(function (el) {
			english[el.dataset.i18nHtml] = el.innerHTML;
		});
		document.querySelectorAll("[data-i18n-attr]").forEach(function (el) {
			eachAttr(el, function (attr, key) { english[key] = el.getAttribute(attr); });
		});
	}

	function eachAttr(el, fn) {
		el.dataset.i18nAttr.split(";").forEach(function (pair) {
			var i = pair.indexOf(":");
			if (i > 0) fn(pair.slice(0, i).trim(), pair.slice(i + 1).trim());
		});
	}

	function locale(code) {
		return code === "ar" ? "ar-u-nu-latn" : code;
	}

	function t(key) {
		return strings[key] != null ? strings[key] : english[key];
	}

	function render(code) {
		root.lang = code;
		root.dir = RTL[code] ? "rtl" : "ltr";

		document.querySelectorAll("[data-i18n]").forEach(function (el) {
			el.textContent = t(el.dataset.i18n);
		});
		// Same-origin dictionaries written for this page; they may carry
		// inline markup on purpose.
		document.querySelectorAll("[data-i18n-html]").forEach(function (el) {
			el.innerHTML = t(el.dataset.i18nHtml);
		});
		document.querySelectorAll("[data-i18n-attr]").forEach(function (el) {
			eachAttr(el, function (attr, key) { el.setAttribute(attr, t(key)); });
		});

		// Arabic prose on the page uses Western digits, so the numbers match it.
		var percent = new Intl.NumberFormat(locale(code), { style: "percent" });
		document.querySelectorAll("[data-percent]").forEach(function (el) {
			el.textContent = percent.format(el.dataset.percent / 100);
		});

		document.querySelector("[data-lang-select]").value = code;
		document.querySelector(".lang-code").textContent = code.toUpperCase();

		syncToggle();
		if (starCount != null) showStars(starCount);
		if (users) showUsers(users);
		if (release) showRelease(release);
		showContributors();
		root.classList.remove("i18n-wait");
		document.dispatchEvent(new Event("gologah:rendered"));
	}

	// Dictionaries are plain scripts rather than JSON so they also load when
	// the page is opened straight from disk (file://), where fetch() can't.
	function load(code) {
		var all = window.GOLOGAH_I18N || {};
		if (code === "en") return Promise.resolve({});
		if (all[code]) return Promise.resolve(all[code]);
		return new Promise(function (resolve, reject) {
			var script = document.createElement("script");
			script.src = "site/i18n/" + code + ".js";
			script.onload = function () {
				var dict = (window.GOLOGAH_I18N || {})[code];
				dict ? resolve(dict) : reject(new Error("i18n " + code));
			};
			script.onerror = function () {
				script.remove();
				reject(new Error("i18n " + code));
			};
			document.head.appendChild(script);
		});
	}

	function setLanguage(code, remember) {
		var id = ++request;
		load(code)
			.then(function (dict) {
				if (id !== request) return;
				strings = dict;
				render(code);
				if (remember) {
					store(LANG_KEY, code);
					var url = new URL(location.href);
					url.searchParams.set("lang", code);
					history.replaceState(null, "", url);
				}
			})
			.catch(function () {
				// Missing or unreachable file: stay in (or fall back to) English.
				if (id !== request) return;
				strings = {};
				render("en");
			});
	}

	// ---------- Theme ----------

	var media = window.matchMedia("(prefers-color-scheme: dark)");

	function currentTheme() {
		return root.dataset.theme || (media.matches ? "dark" : "light");
	}

	function syncToggle() {
		var button = document.querySelector("[data-theme-toggle]");
		if (!english) return; // not started yet
		var dark = currentTheme() === "dark";
		button.setAttribute("aria-label", t(dark ? "theme.toLight" : "theme.toDark"));
		button.setAttribute("aria-pressed", String(dark));
	}

	// Follow the system setting while the visitor hasn't picked one.
	media.addEventListener("change", function () {
		if (!store(THEME_KEY)) {
			delete root.dataset.theme;
			syncToggle();
		}
	});

	// ---------- GitHub stars ----------

	var REPO = "Rayiumir/gologah";
	var STARS_KEY = "gologah-stars";
	var MAX_AGE = 30 * 60 * 1000; // the public API allows 60 requests an hour
	var starCount = null;

	function showStars(count) {
		var badge = document.querySelector("[data-stars]");
		if (typeof count !== "number") return;
		starCount = count;
		// "1.3k" in every language: Intl's compact forms ("1,3 тыс.", "۱٫۳ هزار")
		// are too wide for a badge, and German doesn't shorten below a million.
		var digits = new Intl.NumberFormat(locale(root.lang), { maximumFractionDigits: count >= 10000 ? 0 : 1 });
		badge.querySelector(".stars-count").textContent = count >= 1000 ? digits.format(count / 1000) + "k" : digits.format(count);
		badge.setAttribute("aria-label", fill(t("stars.label"), { n: new Intl.NumberFormat(locale(root.lang)).format(count) }));
		badge.hidden = false;
	}

	function loadStars() {
		var cached = null;
		try {
			cached = JSON.parse(sessionStorage.getItem(STARS_KEY));
		} catch (e) { }
		if (cached && Date.now() - cached.at < MAX_AGE) {
			showStars(cached.count);
			return;
		}
		fetch("https://api.github.com/repos/" + REPO, { headers: { Accept: "application/vnd.github+json" } })
			.then(function (r) {
				if (!r.ok) throw new Error("GitHub API " + r.status);
				return r.json();
			})
			.then(function (repo) {
				showStars(repo.stargazers_count);
				try {
					sessionStorage.setItem(STARS_KEY, JSON.stringify({ count: repo.stargazers_count, at: Date.now() }));
				} catch (e) { }
			})
			.catch(function () {
				// Offline or rate-limited: keep the plain "GitHub" button.
				if (cached) showStars(cached.count);
			});
	}

	// ---------- Active users ----------
	//
	// The app can send one anonymous "still installed" ping a day (only if the
	// user allowed it) to a small Cloudflare Worker (worker/worker.js). Its
	// /stats answers { active: installs seen in the last 30 days, day: in the
	// last 24 hours }. This is "active", not "online right now".

	var STATS_URL = "https://flat-sound-175f.gologah.workers.dev/stats";
	var USERS_KEY = "gologah-users";
	var USERS_MAX_AGE = 5 * 60 * 1000;
	var users = null;

	function validUsers(data) {
		return data && Number.isFinite(data.active) && data.active >= 0;
	}

	function showUsers(data) {
		var line = document.querySelector("[data-live-users]");
		if (!line || !validUsers(data)) return;
		users = data;
		var count = new Intl.NumberFormat(locale(root.lang));
		var parts = [plural("users.month", data.active, count.format(data.active))];
		if (Number.isFinite(data.day)) parts.push(fill(t("users.day"), { n: count.format(data.day) }));
		joinParts(line.querySelector("[data-live-users-text]"), parts);
		line.hidden = false;
	}

	function loadUsers() {
		var cached = null;
		try {
			cached = JSON.parse(sessionStorage.getItem(USERS_KEY));
		} catch (e) { }
		if (cached && Date.now() - cached.at < USERS_MAX_AGE) {
			showUsers(cached.data);
			return;
		}
		fetch(STATS_URL)
			.then(function (r) {
				if (!r.ok) throw new Error("stats " + r.status);
				return r.json();
			})
			.then(function (data) {
				if (!validUsers(data)) throw new Error("stats shape");
				var slim = { active: data.active, day: Number.isFinite(data.day) ? data.day : null };
				showUsers(slim);
				try {
					sessionStorage.setItem(USERS_KEY, JSON.stringify({ data: slim, at: Date.now() }));
				} catch (e) { }
			})
			.catch(function () {
				// Unreachable (or blocked): the line simply stays hidden.
				if (cached) showUsers(cached.data);
			});
	}

	// ---------- Download buttons ----------
	//
	// Read from the latest published release (drafts and pre-releases are
	// skipped by GitHub), so a new release replaces the old one here on its
	// own. Files are matched by extension; the first pattern that matches
	// picks the main download, any others are offered underneath.

	var RELEASE_KEY = "gologah-release";
	var PLATFORMS = {
		windows: [/\.msi$/i, /\.exe$/i, /win(dows|64|32)?[^/]*\.zip$/i],
		linux: [/\.deb$/i, /\.appimage$/i, /\.rpm$/i, /linux[^/]*\.(tar\.(gz|xz|zst)|tgz|zip)$/i, /\.(tar\.(gz|xz|zst)|tgz)$/i]
	};
	var release = null;

	function classify(assets) {
		var found = { windows: [], linux: [] };
		assets.forEach(function (asset) {
			if (/\.(sha\d*|sig|asc|txt|json)$/i.test(asset.name)) return;
			Object.keys(PLATFORMS).forEach(function (platform) {
				var rank = PLATFORMS[platform].findIndex(function (re) { return re.test(asset.name); });
				if (rank !== -1) found[platform].push({ asset: asset, rank: rank });
			});
		});
		Object.keys(found).forEach(function (platform) {
			found[platform] = found[platform]
				.sort(function (a, b) { return a.rank - b.rank || b.asset.download_count - a.asset.download_count; })
				.map(function (x) { return x.asset; });
		});
		return found;
	}

	function visitorPlatform() {
		var p = (navigator.userAgentData && navigator.userAgentData.platform) || navigator.platform || navigator.userAgent;
		if (/win/i.test(p)) return "windows";
		if (/linux|x11/i.test(p) && !/android/i.test(navigator.userAgent)) return "linux";
		return null;
	}

	function fill(template, values) {
		return template.replace(/\{(\w+)\}/g, function (m, k) { return values[k] != null ? values[k] : m; });
	}

	// Picks the plural form for n ("1 download", "5 downloads"; Russian has
	// three forms). A language lists only the forms it needs, at least "other".
	function plural(base, n, text) {
		var dict = root.lang === "en" ? english : strings;
		var form = new Intl.PluralRules(locale(root.lang)).select(n);
		return fill(dict[base + "." + form] || dict[base + ".other"] || english[base + ".other"], { n: text });
	}

	// Puts each part in its own <bdi> so mixed scripts ("v1.1.0", "۹٫۲ MB")
	// keep their order in right-to-left text.
	function joinParts(el, parts) {
		el.textContent = "";
		parts.forEach(function (part, i) {
			if (i) el.append(" · ");
			var bdi = document.createElement("bdi");
			bdi.append(part);
			el.append(bdi);
		});
	}

	function showRelease(data) {
		release = data;
		var loc = locale(root.lang);
		var count = new Intl.NumberFormat(loc);
		var version = data.tag_name.replace(/^v\.?/i, "");
		var files = classify(data.assets || []);
		var total = (data.assets || []).reduce(function (sum, a) { return sum + a.download_count; }, 0);

		function size(bytes) {
			var mb = bytes / 1048576;
			return new Intl.NumberFormat(loc, { style: "unit", unit: "megabyte", maximumFractionDigits: mb < 10 ? 1 : 0 }).format(mb);
		}

		document.querySelectorAll("[data-platform]").forEach(function (button) {
			var main = files[button.dataset.platform][0];
			var meta = button.querySelector("[data-dl-meta]");
			// The version is in the line under the buttons; here only the file.
			var parts = ["v" + version];
			if (main) {
				button.href = main.browser_download_url;
				parts = [size(main.size), plural("dl.downloads", main.download_count, count.format(main.download_count))];
			} else {
				button.href = data.html_url; // nothing for this platform yet
			}
			joinParts(meta, parts);
			meta.hidden = false;
		});

		// Extra formats (an .AppImage next to the .deb, say) as small links.
		document.querySelectorAll("[data-dl-other]").forEach(function (line) {
			var extra = files.windows.slice(1).concat(files.linux.slice(1));
			line.textContent = "";
			if (!extra.length) { line.hidden = true; return; }
			var links = document.createElement("span");
			joinParts(links, extra.map(function (asset) {
				var a = document.createElement("a");
				a.href = asset.browser_download_url;
				a.textContent = asset.name;
				return a;
			}));
			line.append(t("dl.other") + " ", links);
			line.hidden = false;
		});

		var date = new Intl.DateTimeFormat(loc, { dateStyle: "medium" }).format(new Date(data.published_at));
		document.querySelectorAll("[data-release]").forEach(function (line) {
			var notes = document.createElement("a");
			notes.href = data.html_url;
			notes.textContent = t("dl.notes");
			joinParts(line, [fill(t("dl.release"), { v: version, date: date }), plural("dl.total", total, count.format(total)), notes]);
			line.hidden = false;
		});
	}

	function loadRelease() {
		// Put the visitor's own system first, before any network work.
		var mine = visitorPlatform();
		if (mine) {
			document.querySelectorAll("[data-platform]").forEach(function (button) {
				button.classList.toggle("btn-primary", button.dataset.platform === mine);
			});
			var group = document.querySelector(".actions");
			group.prepend(group.querySelector('[data-platform="' + mine + '"]'));
		}

		var cached = null;
		try {
			cached = JSON.parse(sessionStorage.getItem(RELEASE_KEY));
		} catch (e) { }
		if (cached && Date.now() - cached.at < MAX_AGE) {
			showRelease(cached.data);
			return;
		}
		fetch("https://api.github.com/repos/" + REPO + "/releases/latest", { headers: { Accept: "application/vnd.github+json" } })
			.then(function (r) {
				if (!r.ok) throw new Error("GitHub API " + r.status);
				return r.json();
			})
			.then(function (data) {
				// Keep only what the page uses, so the cache stays small.
				var slim = {
					tag_name: data.tag_name,
					html_url: data.html_url,
					published_at: data.published_at,
					assets: (data.assets || []).map(function (a) {
						return { name: a.name, size: a.size, download_count: a.download_count, browser_download_url: a.browser_download_url };
					})
				};
				showRelease(slim);
				try {
					sessionStorage.setItem(RELEASE_KEY, JSON.stringify({ data: slim, at: Date.now() }));
				} catch (e) { }
			})
			.catch(function () {
				// No release yet, offline or rate-limited: the buttons keep
				// pointing at the releases page.
				if (cached) showRelease(cached.data);
			});
	}

	// ---------- Contributors ----------

	var CONTRIBUTORS_KEY = "gologah-contributors";
	var contributors = null;      // list once loaded
	var contributorsState = "loading"; // loading | ready | error

	function showContributors() {
		var list = document.querySelector("[data-contributors]");
		if (!list) return;
		list.innerHTML = "";

		function note(key) {
			var li = document.createElement("li");
			li.className = "contributors-loading";
			li.textContent = t(key);
			list.appendChild(li);
		}

		if (contributorsState === "loading") return note("contributors.loading");
		if (contributorsState === "error") return note("contributors.error");
		if (!contributors || !contributors.length) return note("contributors.empty");

		var fmt = new Intl.NumberFormat(locale(root.lang));
		contributors.forEach(function (c) {
			var li = document.createElement("li");
			li.className = "contributor";

			var a = document.createElement("a");
			a.href = c.html_url;
			a.target = "_blank";
			a.rel = "noopener noreferrer";
			a.setAttribute("aria-label", c.login);

			var img = document.createElement("img");
			img.src = c.avatar_url + "&s=144";
			img.alt = "";
			img.width = 72;
			img.height = 72;
			img.loading = "lazy";
			img.decoding = "async";

			var name = document.createElement("span");
			name.textContent = c.login;

			a.appendChild(img);
			a.appendChild(name);

			var commits = document.createElement("span");
			commits.className = "contributor-commits";
			commits.textContent = plural("contributors.commits", c.contributions, fmt.format(c.contributions));

			li.appendChild(a);
			li.appendChild(commits);
			list.appendChild(li);
		});
	}

	function setContributors(data) {
		contributors = data;
		contributorsState = "ready";
		showContributors();
	}

	function loadContributors() {
		if (!document.querySelector("[data-contributors]")) return;
		showContributors(); // the "loading" note

		var cached = null;
		try {
			cached = JSON.parse(sessionStorage.getItem(CONTRIBUTORS_KEY));
		} catch (e) { }
		if (cached && Date.now() - cached.at < MAX_AGE) {
			setContributors(cached.data);
			return;
		}
		fetch("https://api.github.com/repos/" + REPO + "/contributors?per_page=30", {
			headers: { Accept: "application/vnd.github+json" }
		})
			.then(function (r) {
				if (!r.ok) throw new Error("GitHub API " + r.status);
				return r.json();
			})
			.then(function (data) {
				var slim = data
					.filter(function (c) { return c.type === "User"; })
					.map(function (c) {
						return {
							login: c.login,
							avatar_url: c.avatar_url,
							html_url: c.html_url,
							contributions: c.contributions
						};
					});
				setContributors(slim);
				try {
					sessionStorage.setItem(CONTRIBUTORS_KEY, JSON.stringify({ data: slim, at: Date.now() }));
				} catch (e) { }
			})
			.catch(function () {
				if (cached) return setContributors(cached.data);
				contributorsState = "error";
				showContributors();
			});
	}

	// ---------- Screenshot tabs ----------
	//
	// The tabs are a CSS-only radio group; this only adds comfort on small
	// screens: the chosen tab scrolls into view, a soft edge shows which side
	// still has tabs hidden, and a swipe over the screenshot moves to the
	// next or previous one.

	function initTabs() {
		var strip = document.querySelector("[data-shot-tabs]");
		if (!strip) return;
		var wrap = strip.parentNode;
		var inputs = Array.prototype.slice.call(document.querySelectorAll(".shot-input"));

		function fades() {
			var max = strip.scrollWidth - strip.clientWidth;
			var pos = strip.scrollLeft;
			var hiddenLeft, hiddenRight;
			if (root.dir === "rtl") { // scrollLeft runs from 0 down to -max
				hiddenRight = pos < -2;
				hiddenLeft = pos > -max + 2;
			} else {
				hiddenLeft = pos > 2;
				hiddenRight = pos < max - 2;
			}
			wrap.style.setProperty("--fade-l", max > 2 && hiddenLeft ? "28px" : "0px");
			wrap.style.setProperty("--fade-r", max > 2 && hiddenRight ? "28px" : "0px");
		}

		function reveal(smooth) {
			var checked = document.querySelector(".shot-input:checked");
			var label = checked && strip.querySelector('[for="' + checked.id + '"]');
			if (!label || strip.scrollWidth <= strip.clientWidth) return fades();
			var reduce = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
			// Scroll the strip only (not the page) so the section doesn't jump.
			// Measured on screen, so it holds in both text directions.
			var lr = label.getBoundingClientRect(), sr = strip.getBoundingClientRect();
			var left = strip.scrollLeft + (lr.left + lr.width / 2) - (sr.left + sr.width / 2);
			strip.scrollTo({ left: left, behavior: smooth && !reduce ? "smooth" : "auto" });
			setTimeout(fades, smooth ? 350 : 0);
		}

		inputs.forEach(function (input) {
			input.addEventListener("change", function () { reveal(true); });
		});
		strip.addEventListener("scroll", fades, { passive: true });
		window.addEventListener("resize", function () { reveal(false); });
		window.addEventListener("load", function () { reveal(false); });
		reveal(false);
		// Labels change width when the language does.
		document.addEventListener("gologah:rendered", function () { reveal(false); });

		// Swipe over the screenshot: left/right moves between tabs.
		var frames = document.querySelector(".shot-frames");
		var startX = 0, startY = 0, tracking = false;
		frames.addEventListener("touchstart", function (e) {
			if (e.touches.length !== 1) { tracking = false; return; }
			tracking = true;
			startX = e.touches[0].clientX;
			startY = e.touches[0].clientY;
		}, { passive: true });
		frames.addEventListener("touchend", function (e) {
			if (!tracking) return;
			tracking = false;
			var dx = e.changedTouches[0].clientX - startX;
			var dy = e.changedTouches[0].clientY - startY;
			if (Math.abs(dx) < 50 || Math.abs(dx) < Math.abs(dy) * 1.5) return;
			// Swiping towards the end of the line (left in LTR) goes to the next tab.
			var forward = root.dir === "rtl" ? dx > 0 : dx < 0;
			var i = inputs.findIndex(function (x) { return x.checked; });
			var next = inputs[i + (forward ? 1 : -1)];
			if (next) { next.checked = true; next.dispatchEvent(new Event("change", { bubbles: true })); }
		}, { passive: true });
	}

	// ---------- Start ----------

	document.addEventListener("DOMContentLoaded", function () {
		collectEnglish();
		// Strings that only the script uses, so they have no element to read from.
		english["theme.toDark"] = "Switch to dark theme";
		english["theme.toLight"] = "Switch to light theme";
		english["stars.label"] = "{n} stars on GitHub";
		english["users.month.one"] = "{n} active user in the last 30 days";
		english["users.month.other"] = "{n} active users in the last 30 days";
		english["users.day"] = "{n} in the last 24 hours";
		english["dl.downloads.one"] = "{n} download";
		english["dl.downloads.other"] = "{n} downloads";
		english["dl.total.one"] = "{n} download in total";
		english["dl.total.other"] = "{n} downloads in total";
		english["dl.release"] = "Version {v}, released {date}";
		english["dl.notes"] = "Release notes";
		english["dl.other"] = "Other formats:";
		english["nav.support"] = "Support Us";
		english["contributors.title"] = "Contributors";
		english["contributors.lede"] = "People who help build Gologah.";
		english["contributors.loading"] = "Loading contributors…";
		english["contributors.error"] = "Could not load contributors.";
		english["contributors.empty"] = "No contributors found.";
		english["contributors.commits.one"] = "{n} commit";
		english["contributors.commits.other"] = "{n} commits";

		var select = document.querySelector("[data-lang-select]");
		select.addEventListener("change", function () { setLanguage(select.value, true); });

		document.querySelector("[data-theme-toggle]").addEventListener("click", function () {
			var next = currentTheme() === "dark" ? "light" : "dark";
			root.dataset.theme = next;
			store(THEME_KEY, next);
			syncToggle();
		});

		// The inline script in <head> already chose the language.
		setLanguage(root.lang || "en", false);
		loadStars();
		loadUsers();
		loadRelease();
		loadContributors();
		initTabs();
	});
})();
