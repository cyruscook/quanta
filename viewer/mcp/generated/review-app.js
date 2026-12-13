/*! MIT License

Copyright (c) 2016-2025 Ryan Carniato

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE. */
// node_modules/solid-js/dist/solid.js
var e = {
	context: void 0,
	registry: void 0,
	effects: void 0,
	done: !1,
	getContextId() {
		return t(this.context.count);
	},
	getNextContextId() {
		return t(this.context.count++);
	}
};
function t(t) {
	let n = String(t), r = n.length - 1;
	return e.context.id + (r ? String.fromCharCode(96 + r) : "") + n;
}
function n(t) {
	e.context = t;
}
var r = (e, t) => e === t, i = Symbol("solid-proxy"), a = Symbol("solid-track"), o = { equals: r }, s = null, c = re, l = 1, u = 2, d = {
	owned: null,
	cleanups: null,
	context: null,
	owner: null
}, f = null, p = null, m = null, h = null, g = null, _ = 0;
function v(e, t) {
	let n = m, r = f, i = e.length === 0, a = t === void 0 ? r : t, o = i ? d : {
		owned: null,
		cleanups: null,
		context: a ? a.context : null,
		owner: a
	}, s = i ? e : () => e(y(o));
	f = o, m = null;
	try {
		return R(s, !0);
	} finally {
		m = n, f = r;
	}
}
function y(e) {
	return () => T(() => z(e));
}
function b(e, t) {
	t = t ? Object.assign({}, o, t) : o;
	let n = {
		value: e,
		observers: null,
		observerSlots: null,
		comparator: t.equals || void 0
	};
	return [P.bind(n), (e) => (typeof e == "function" && (e = p && p.running && p.sources.has(n) ? e(n.tValue) : e(n.value)), F(n, e))];
}
function x(e, t, n) {
	I(te(e, t, !1, l));
}
function S(e, t, n) {
	c = ie;
	let r = te(e, t, !1, l), i = M && j(M);
	i && (r.suspense = i), n && n.render || (r.user = !0), g ? g.push(r) : I(r);
}
function C(e, t, n) {
	n = n ? Object.assign({}, o, n) : o;
	let r = te(e, t, !0, 0);
	return r.observers = null, r.observerSlots = null, r.comparator = n.equals || void 0, I(r), P.bind(r);
}
function w(e) {
	return R(e, !1);
}
function T(e) {
	if (m === null) return e();
	let t = m;
	m = null;
	try {
		return e();
	} finally {
		m = t;
	}
}
function E(e) {
	S(() => T(e));
}
function D(e) {
	return f === null || (f.cleanups === null ? f.cleanups = [e] : f.cleanups.push(e)), e;
}
function O() {
	return m;
}
var [k, A] = /*@__PURE__*/ b(!1);
function j(e) {
	let t;
	return f && f.context && (t = f.context[e.id]) !== void 0 ? t : e.defaultValue;
}
var M;
function N(e) {
	e.observerSlots = e.observers.map((t, n) => {
		let r = t.sources;
		if (!r) return -1;
		for (let i = r.length - 1; i >= 0; i--) if (r[i] === e && t.sourceSlots && t.sourceSlots[i] === n) return i;
		return r.lastIndexOf(e);
	});
}
function P() {
	let e = p && p.running;
	if (this.sources && (e ? this.tState : this.state)) {
		if ((e ? this.tState : this.state) === l) I(this);
		else {
			let e = h;
			h = null, R(() => ae(this), !1), h = e;
		}
	}
	if (m) {
		let e = this.observers;
		if (!e || e[e.length - 1] !== m) {
			let t = e ? e.length : 0;
			if (m.sources) m.sources.push(this), m.sourceSlots.push(t);
			else {
				let e = [this], n = [t];
				m.sources = e, m.sourceSlots = n;
			}
			if (e) this.observerSlots && this.observerSlots.length === e.length || N(this), e.push(m), this.observerSlots.push(m.sources.length - 1);
			else {
				let e = [m], t = [m.sources.length - 1];
				this.observers = e, this.observerSlots = t;
			}
		}
	}
	return e && p.sources.has(this) ? this.tValue : this.value;
}
function F(e, t, n) {
	let r = p && p.running && p.sources.has(e) ? e.tValue : e.value;
	if (!e.comparator || !e.comparator(r, t)) {
		if (p) {
			let r = p.running;
			(r || !n && p.sources.has(e)) && (p.sources.add(e), e.tValue = t), r || (e.value = t);
		} else e.value = t;
		e.observers && e.observers.length && R(() => {
			for (let t = 0; t < e.observers.length; t += 1) {
				let n = e.observers[t], r = p && p.running;
				r && p.disposed.has(n) || ((r ? !n.tState : !n.state) && (n.pure ? h.push(n) : g.push(n), n.observers && oe(n)), r ? n.tState = l : n.state = l);
			}
			if (h.length > 1e6) throw h = [], Error();
		}, !1);
	}
	return t;
}
function I(e) {
	if (!e.fn) return;
	z(e, !0);
	let t = _;
	ee(e, p && p.running && p.sources.has(e) ? e.tValue : e.value, t), p && !p.running && p.sources.has(e) && queueMicrotask(() => {
		R(() => {
			p && (p.running = !0), m = f = e, ee(e, e.tValue, t), m = f = null;
		}, !1);
	});
}
function ee(e, t, n) {
	let r, i = f, a = m;
	m = f = e;
	try {
		r = e.fn(t);
	} catch (t) {
		return e.pure && (p && p.running ? (e.tState = l, e.tOwned && e.tOwned.forEach((e) => z(e)), e.tOwned = void 0) : (e.state = l, e.owned && e.owned.forEach((e) => z(e)), e.owned = null)), e.updatedAt = n + 1, V(t);
	} finally {
		m = a, f = i;
	}
	(!e.updatedAt || e.updatedAt <= n) && (e.updatedAt != null && "observers" in e ? F(e, r, !0) : p && p.running && e.pure ? (p.sources.has(e) || (e.value = r), p.sources.add(e), e.tValue = r) : e.value = r, e.updatedAt = n);
}
function te(e, t, n, r = l, i) {
	let a = {
		fn: e,
		state: r,
		updatedAt: null,
		owned: null,
		sources: null,
		sourceSlots: null,
		cleanups: null,
		value: t,
		owner: f,
		context: f ? f.context : null,
		pure: n
	};
	return p && p.running && (a.state = 0, a.tState = r), f === null || f !== d && (p && p.running && f.pure ? f.tOwned ? f.tOwned.push(a) : f.tOwned = [a] : f.owned ? f.owned.push(a) : f.owned = [a]), a;
}
function L(e) {
	let t = p && p.running;
	if ((t ? e.tState : e.state) === 0) return;
	if ((t ? e.tState : e.state) === u) return ae(e);
	if (e.suspense && T(e.suspense.inFallback)) return e.suspense.effects.push(e);
	let n = [e];
	for (; (e = e.owner) && (!e.updatedAt || e.updatedAt < _);) {
		if (t && p.disposed.has(e)) return;
		(t ? e.tState : e.state) && n.push(e);
	}
	for (let r = n.length - 1; r >= 0; r--) {
		if (e = n[r], t) {
			let t = e, i = n[r + 1];
			for (; (t = t.owner) && t !== i;) if (p.disposed.has(t)) return;
		}
		if ((t ? e.tState : e.state) === l) I(e);
		else if ((t ? e.tState : e.state) === u) {
			let t = h;
			h = null, R(() => ae(e, n[0]), !1), h = t;
		}
	}
}
function R(e, t) {
	if (h) return e();
	let n = !1;
	t || (h = []), g ? n = !0 : g = [], _++;
	try {
		let t = e();
		return ne(n), t;
	} catch (e) {
		n || (g = null), h = null, V(e);
	}
}
function ne(e) {
	if (h &&= (re(h), null), e) return;
	let t;
	if (p) {
		if (!p.promises.size && !p.queue.size) {
			let e = p.sources, n = p.disposed;
			g.push.apply(g, p.effects), t = p.resolve;
			for (let e of g) "tState" in e && (e.state = e.tState), delete e.tState;
			p = null, R(() => {
				for (let e of n) z(e);
				for (let t of e) {
					if (t.value = t.tValue, t.owned) for (let e = 0, n = t.owned.length; e < n; e++) z(t.owned[e]);
					t.tOwned && (t.owned = t.tOwned), delete t.tValue, delete t.tOwned, t.tState = 0;
				}
				A(!1);
			}, !1);
		} else if (p.running) {
			p.running = !1, p.effects.push.apply(p.effects, g), g = null, A(!0);
			return;
		}
	}
	let n = g;
	g = null, n.length && R(() => c(n), !1), t && t();
}
function re(e) {
	for (let t = 0; t < e.length; t++) L(e[t]);
}
function ie(t) {
	let r, i = 0;
	for (r = 0; r < t.length; r++) {
		let e = t[r];
		e.user ? t[i++] = e : L(e);
	}
	if (e.context) {
		if (e.count) {
			e.effects ||= [], e.effects.push(...t.slice(0, i));
			return;
		}
		n();
	}
	for (e.effects && (e.done || !e.count) && (t = [...e.effects, ...t], i += e.effects.length, delete e.effects), r = 0; r < i; r++) L(t[r]);
}
function ae(e, t) {
	let n = p && p.running;
	n ? e.tState = 0 : e.state = 0;
	for (let r = 0; r < e.sources.length; r += 1) {
		let i = e.sources[r];
		if (i.sources) {
			let e = n ? i.tState : i.state;
			e === l ? i !== t && (!i.updatedAt || i.updatedAt < _) && L(i) : e === u && ae(i, t);
		}
	}
}
function oe(e) {
	let t = p && p.running;
	for (let n = 0; n < e.observers.length; n += 1) {
		let r = e.observers[n];
		(t ? !r.tState : !r.state) && (t ? r.tState = u : r.state = u, r.pure ? h.push(r) : g.push(r), r.observers && oe(r));
	}
}
function se(e) {
	p && p.sources.has(e) && (p.sources.delete(e), delete e.tValue);
}
function z(e, t) {
	let n;
	if (e.sources) for (; e.sources.length;) {
		let n = e.sources.pop(), r = e.sourceSlots.pop(), i = n.observers;
		if (i && i.length) {
			n.observerSlots && n.observerSlots.length === i.length || N(n);
			let e = i.pop(), t = n.observerSlots.pop();
			r < i.length && (e.sourceSlots[t] = r, i[r] = e, n.observerSlots[r] = t);
		}
		t || i && i.length || !p || se(n);
	}
	if (e.tOwned) {
		for (n = e.tOwned.length - 1; n >= 0; n--) z(e.tOwned[n]);
		delete e.tOwned;
	}
	if (p && p.running && e.pure) B(e, !0);
	else if (e.owned) {
		for (n = e.owned.length - 1; n >= 0; n--) z(e.owned[n]);
		e.owned = null;
	}
	if (t || se(e), e.cleanups) {
		for (n = e.cleanups.length - 1; n >= 0; n--) e.cleanups[n]();
		e.cleanups = null;
	}
	p && p.running ? e.tState = 0 : e.state = 0;
}
function B(e, t) {
	if (t || (e.tState = 0, p.disposed.add(e), se(e)), e.owned) for (let t = 0; t < e.owned.length; t++) B(e.owned[t]);
}
function ce(e) {
	return e instanceof Error ? e : Error(typeof e == "string" ? e : "Unknown error", { cause: e });
}
function le(e, t, n) {
	try {
		for (let n of t) n(e);
	} catch (e) {
		V(e, n && n.owner || null);
	}
}
function V(e, t = f) {
	let n = s && t && t.context && t.context[s], r = ce(e);
	if (!n) throw r;
	g ? g.push({
		fn() {
			le(r, n, t);
		},
		state: l
	}) : le(r, n, t);
}
var ue = Symbol("fallback");
function de(e) {
	for (let t = 0; t < e.length; t++) e[t]();
}
function fe(e, t, n = {}) {
	let r = [], i = [], o = [], s = 0, c = t.length > 1 ? [] : null;
	return D(() => de(o)), () => {
		let l = e() || [], u = l.length, d, f;
		return l[a], T(() => {
			let e, t, a, m, h, g, _, y, b;
			if (u === 0) s !== 0 && (de(o), o = [], r = [], i = [], s = 0, c &&= []), n.fallback && (r = [ue], i[0] = v((e) => (o[0] = e, n.fallback())), s = 1);
			else if (s === 0) {
				for (i = Array(u), f = 0; f < u; f++) r[f] = l[f], i[f] = v(p);
				s = u;
			} else {
				for (a = Array(u), m = Array(u), c && (h = Array(u)), g = 0, _ = Math.min(s, u); g < _ && r[g] === l[g]; g++);
				for (_ = s - 1, y = u - 1; _ >= g && y >= g && r[_] === l[y]; _--, y--) a[y] = i[_], m[y] = o[_], c && (h[y] = c[_]);
				for (e = /* @__PURE__ */ new Map(), t = Array(y + 1), f = y; f >= g; f--) b = l[f], d = e.get(b), t[f] = d === void 0 ? -1 : d, e.set(b, f);
				for (d = g; d <= _; d++) b = r[d], f = e.get(b), f !== void 0 && f !== -1 ? (a[f] = i[d], m[f] = o[d], c && (h[f] = c[d]), f = t[f], e.set(b, f)) : o[d]();
				for (f = g; f < u; f++) f in a ? (i[f] = a[f], o[f] = m[f], c && (c[f] = h[f], c[f](f))) : i[f] = v(p);
				i = i.slice(0, s = u), r = l.slice(0);
			}
			return i;
		});
		function p(e) {
			if (o[f] = e, c) {
				let [e, n] = b(f);
				return c[f] = n, t(l[f], e);
			}
			return t(l[f]);
		}
	};
}
function pe(e, t, n = {}) {
	let r = [], i = [], o = [], s = [], c = 0, l;
	return D(() => de(o)), () => {
		let u = e() || [], d = u.length;
		return u[a], T(() => {
			if (d === 0) return c !== 0 && (de(o), o = [], r = [], i = [], c = 0, s = []), n.fallback && (r = [ue], i[0] = v((e) => (o[0] = e, n.fallback())), c = 1), i;
			for (r[0] === ue && (o[0](), o = [], r = [], i = [], c = 0), l = 0; l < d; l++) l < r.length && r[l] !== u[l] ? s[l](() => u[l]) : l >= r.length && (i[l] = v(f));
			for (; l < r.length; l++) o[l]();
			return c = s.length = o.length = d, r = u.slice(0), i = i.slice(0, c);
		});
		function f(e) {
			o[l] = e;
			let [n, r] = b(u[l]);
			return s[l] = r, t(n, l);
		}
	};
}
function H(e, t) {
	return T(() => e(t || {}));
}
var me = (e) => `Stale read from <${e}>.`;
function he(e) {
	let t = "fallback" in e && { fallback: () => e.fallback };
	return C(fe(() => e.each, e.children, t || void 0));
}
function ge(e) {
	let t = "fallback" in e && { fallback: () => e.fallback };
	return C(pe(() => e.each, e.children, t || void 0));
}
function _e(e) {
	let t = e.keyed, n = C(() => e.when, void 0, void 0), r = t ? n : C(n, void 0, { equals: (e, t) => !e == !t });
	return C(() => {
		let i = r();
		if (i) {
			let a = e.children;
			return typeof a == "function" && a.length > 0 ? T(() => a(t ? i : () => {
				if (!T(r)) throw me("Show");
				return n();
			})) : a;
		}
		return e.fallback;
	}, void 0, void 0);
}
// node_modules/solid-js/web/dist/web.js
var ve = (e) => C(() => e());
function ye(e, t, n) {
	let r = n.length, i = t.length, a = r, o = 0, s = 0, c = t[i - 1].nextSibling, l = null;
	for (; o < i || s < a;) if (t[o] === n[s]) o++, s++;
	else {
		for (; t[i - 1] === n[a - 1];) i--, a--;
		if (i === o) {
			let t = a < r ? s ? n[s - 1].nextSibling : n[a - s] : c;
			for (; s < a;) e.insertBefore(n[s++], t);
		} else if (a === s) for (; o < i;) l && l.has(t[o]) || t[o].remove(), o++;
		else if (t[o] === n[a - 1] && n[s] === t[i - 1]) {
			let r = t[--i].nextSibling;
			e.insertBefore(n[s++], t[o++].nextSibling), e.insertBefore(n[--a], r), t[i] = n[a];
		} else {
			if (!l) {
				l = /* @__PURE__ */ new Map();
				let e = s;
				for (; e < a;) l.set(n[e], e++);
			}
			let r = l.get(t[o]);
			if (r != null) {
				if (s < r && r < a) {
					let c = o, u = 1, d;
					for (; ++c < i && c < a && (d = l.get(t[c])) != null && d === r + u;) u++;
					if (u > r - s) {
						let i = t[o];
						for (; s < r;) e.insertBefore(n[s++], i);
					} else e.replaceChild(n[s++], t[o++]);
				} else o++;
			} else t[o++].remove();
		}
	}
}
var be = "_$DX_DELEGATE";
function xe(e, t, n, r = {}) {
	let i;
	return v((r) => {
		i = r, t === document ? e() : G(t, e(), !n && t.firstChild ? null : void 0, n);
	}, r.owner), () => {
		i(), t.textContent = "";
	};
}
function U(e, t, n, r) {
	let i, a = () => {
		let t = r ? document.createElementNS("http://www.w3.org/1998/Math/MathML", "template") : document.createElement("template");
		return t.innerHTML = e, n ? t.content.firstChild.firstChild : r ? t.firstChild : t.content.firstChild;
	}, o = t ? () => T(() => document.importNode(i ||= a(), !0)) : () => (i ||= a()).cloneNode(!0);
	return o.cloneNode = o, o;
}
function Se(e, t = window.document) {
	let n = t[be] || (t[be] = /* @__PURE__ */ new Set());
	for (let r = 0, i = e.length; r < i; r++) {
		let i = e[r];
		n.has(i) || (n.add(i), t.addEventListener(i, we));
	}
}
function W(e, t, n) {
	K(e) || (n == null ? e.removeAttribute(t) : e.setAttribute(t, n));
}
function Ce(e, t) {
	K(e) || (t == null ? e.removeAttribute("class") : e.className = t);
}
function G(e, t, n, r) {
	if (n !== void 0 && !r && (r = []), typeof t != "function") return Te(e, t, r, n);
	x((r) => Te(e, t(), r, n), r);
}
function K(t) {
	return !!e.context && !e.done && (!t || t.isConnected);
}
function we(t) {
	if (e.registry && e.events && e.events.find(([e, n]) => n === t)) return;
	let n = t.target, r = `$$${t.type}`, i = t.target, a = t.currentTarget, o = (e) => Object.defineProperty(t, "target", {
		configurable: !0,
		value: e
	}), s = () => {
		let e = n[r];
		if (e && !n.disabled) {
			let i = n[`${r}Data`];
			if (i === void 0 ? e.call(n, t) : e.call(n, i, t), t.cancelBubble) return;
		}
		return n.host && typeof n.host != "string" && !n.host._$host && n.contains(t.target) && o(n.host), !0;
	}, c = () => {
		for (; s() && (n = n._$host || n.parentNode || n.host););
	};
	Object.defineProperty(t, "currentTarget", {
		configurable: !0,
		get() {
			return n || document;
		}
	}), e.registry && !e.done && (e.done = _$HY.done = !0);
	try {
		if (t.composedPath) {
			let e = t.composedPath();
			o(e[0]);
			for (let t = 0; t < e.length - 2 && (n = e[t], s()); t++) {
				if (n._$host) {
					n = n._$host, c();
					break;
				}
				if (n.parentNode === a) break;
			}
		} else c();
		o(i);
	} finally {
		t = n = null;
	}
}
function Te(e, t, n, r, i) {
	let a = K(e);
	if (a) {
		!n && (n = [...e.childNodes]);
		let t = [];
		for (let e = 0; e < n.length; e++) {
			let r = n[e];
			r.nodeType === 8 && r.data.slice(0, 2) === "!$" ? r.remove() : t.push(r);
		}
		n = t;
	}
	for (; typeof n == "function";) n = n();
	if (t === n) return n;
	let o = typeof t, s = r !== void 0;
	if (e = s && n[0] && n[0].parentNode || e, o === "string" || o === "number") {
		if (a || o === "number" && (t = t.toString(), t === n)) return n;
		if (s) {
			let i = n[0];
			i && i.nodeType === 3 ? i.data !== t && (i.data = t) : i = document.createTextNode(t), n = q(e, n, r, i);
		} else n = n !== "" && typeof n == "string" ? e.firstChild.data = t : e.textContent = t;
	} else if (t == null || o === "boolean") {
		if (a) return n;
		n = q(e, n, r);
	} else if (o === "function") return x(() => {
		let i = t();
		for (; typeof i == "function";) i = i();
		n = Te(e, i, n, r);
	}), () => n;
	else if (Array.isArray(t)) {
		let o = [], c = n && Array.isArray(n);
		if (Ee(o, t, n, i)) return x(() => n = Te(e, o, n, r, !0)), () => n;
		if (a) {
			if (!o.length) return n;
			if (r === void 0) return n = [...e.childNodes];
			let t = o[0];
			if (t.parentNode !== e) return n;
			let i = [t];
			for (; (t = t.nextSibling) !== r;) i.push(t);
			return n = i;
		}
		if (o.length === 0) {
			if (n = q(e, n, r), s) return n;
		} else c ? n.length === 0 ? De(e, o, r) : ye(e, n, o) : (n && q(e), De(e, o));
		n = o;
	} else if (t.nodeType) {
		if (a && t.parentNode) return n = s ? [t] : t;
		if (Array.isArray(n)) {
			if (s) return n = q(e, n, r, t);
			q(e, n, null, t);
		} else n == null || n === "" || !e.firstChild ? e.appendChild(t) : e.replaceChild(t, e.firstChild);
		n = t;
	}
	return n;
}
function Ee(e, t, n, r) {
	let i = !1;
	for (let a = 0, o = t.length; a < o; a++) {
		let o = t[a], s = n && n[e.length], c;
		if (o != null && o !== !0 && o !== !1) {
			if ((c = typeof o) == "object" && o.nodeType) e.push(o);
			else if (Array.isArray(o)) i = Ee(e, o, s) || i;
			else if (c === "function") {
				if (r) {
					for (; typeof o == "function";) o = o();
					i = Ee(e, Array.isArray(o) ? o : [o], Array.isArray(s) ? s : [s]) || i;
				} else e.push(o), i = !0;
			} else {
				let t = String(o);
				s && s.nodeType === 3 && s.data === t ? e.push(s) : e.push(document.createTextNode(t));
			}
		}
	}
	return i;
}
function De(e, t, n = null) {
	for (let r = 0, i = t.length; r < i; r++) e.insertBefore(t[r], n);
}
function q(e, t, n, r) {
	if (n === void 0) return e.textContent = "";
	let i = r || document.createTextNode("");
	if (t.length) {
		let r = !1;
		for (let a = t.length - 1; a >= 0; a--) {
			let o = t[a];
			if (i !== o) {
				let t = o.parentNode === e;
				!r && !a ? t ? e.replaceChild(i, o) : e.insertBefore(i, n) : t && o.remove();
			} else r = !0;
		}
	} else e.insertBefore(i, n);
	return [i];
}
// review/FeedbackSummary.tsx
var Oe = /*#__PURE__*/ U("<button type=button>Edit"), ke = /*#__PURE__*/ U("<li><h3></h3><p>");
function Ae(e) {
	return H(he, {
		get each() {
			return e.entries;
		},
		children: (t, n) => {
			let r = () => !!t.comment?.trim();
			return (() => {
				var i = ke(), a = i.firstChild, o = a.nextSibling;
				return G(a, () => t.label), G(o, (() => {
					var e = ve(() => !!r());
					return () => e() ? t.comment : "No comment";
				})()), G(i, H(_e, {
					get when() {
						return e.editable;
					},
					get children() {
						var t = Oe();
						return t.$$click = () => e.edit(n()), x((r) => {
							var i = `Edit comment for revision ${n() + 1}`, a = e.busy;
							return i !== r.e && W(t, "aria-label", r.e = i), a !== r.t && (t.disabled = r.t = a), r;
						}, {
							e: void 0,
							t: void 0
						}), t;
					}
				}), null), x(() => Ce(o, r() ? void 0 : e.emptyClass)), i;
			})();
		}
	});
}
Se(["click"]);
// mcp/ProjectDialogs.tsx
var je = /*#__PURE__*/ U("<section id=project-decision aria-labelledby=decision-heading><h2 id=decision-heading></h2><p id=decision-description></p><div class=project-actions><button id=approve-revision class=primary type=button>Save this revision</button><button id=export-revision type=button>Export this revision</button><button id=refine-revision type=button>Develop another version</button></div><p id=decision-status role=status>"), J = /*#__PURE__*/ U("<dialog id=export-dialog aria-labelledby=export-heading><div class=summary-header><h2 id=export-heading>Export photograph</h2><button class=icon-button id=export-close type=button aria-label=\"Close export\">×</button></div><div class=export-body><p id=export-source></p><label for=export-format>File format</label><select id=export-format><option value=jpeg>JPEG · 8-bit</option><option value=png>PNG · 8-bit</option><option value=tiff>TIFF · 16-bit</option></select><label for=export-profile>Color profile</label><select id=export-profile><option value=srgb>sRGB</option><option value=display_p3>Display P3</option></select><button class=primary id=export-create type=button>Export full resolution</button><p id=export-status role=status></p><div id=delivery hidden><p id=delivery-name></p><p id=delivery-path></p><button id=delivery-open type=button hidden>Open exported file</button><button id=delivery-download type=button>Prepare download</button><a id=delivery-link hidden>Download photograph"), Me = /*#__PURE__*/ U("<dialog id=review-summary aria-labelledby=review-summary-heading aria-describedby=review-summary-description><div class=summary-header><div><h2 id=review-summary-heading></h2><p id=review-summary-description></p></div><button id=review-summary-close class=icon-button type=button aria-label=\"Close feedback summary\"autofocus>×</button></div><ol id=review-summary-items></ol><div class=summary-footer><p id=review-submit-error class=feedback-error role=alert></p><button id=review-submit type=button class=primary>");
function Ne(e) {
	let t = e.view;
	return (() => {
		var n = je(), r = n.firstChild, i = r.nextSibling, a = i.nextSibling, o = a.firstChild, s = o.nextSibling, c = s.nextSibling, l = a.nextSibling;
		return G(r, () => t.saved ? "Saved version" : "Choose this version"), G(i, () => t.description), o.$$click = () => e.actions().approve(), s.$$click = () => e.actions().export(), c.$$click = () => e.actions().refine(), G(l, () => t.status), x((e) => {
			var r = !t.active, i = t.busy || t.saved || !t.active, a = t.busy, l = t.busy;
			return r !== e.e && (n.hidden = e.e = r), i !== e.t && (o.disabled = e.t = i), a !== e.a && (s.disabled = e.a = a), l !== e.o && (c.disabled = e.o = l), e;
		}, {
			e: void 0,
			t: void 0,
			a: void 0,
			o: void 0
		}), n;
	})();
}
function Pe() {
	return J();
}
function Fe(e) {
	let t = e.view;
	return (() => {
		var n = Me(), r = n.firstChild, i = r.firstChild, a = i.firstChild, o = a.nextSibling, s = i.nextSibling, c = r.nextSibling, l = c.nextSibling, u = l.firstChild, d = u.nextSibling;
		return G(a, () => t.title), G(o, () => t.description), s.$$click = () => e.actions().closeSummary(), G(c, H(Ae, {
			get entries() {
				return t.entries;
			},
			get editable() {
				return !t.submitted;
			},
			get busy() {
				return t.saving;
			},
			emptyClass: "summary-empty",
			edit: (t) => e.actions().editComment(t)
		})), G(u, () => t.error), d.$$click = () => void e.actions().submit(), G(d, () => t.saving ? "Submitting…" : "Submit feedback"), x((e) => {
			var n = t.submitted, r = !t.error, i = !t.canSubmit;
			return n !== e.e && (l.hidden = e.e = n), r !== e.t && (u.hidden = e.t = r), i !== e.a && (d.disabled = e.a = i), e;
		}, {
			e: void 0,
			t: void 0,
			a: void 0
		}), n;
	})();
}
Se(["click"]);
// mcp/Comparison.tsx
var Ie = /*#__PURE__*/ U("<section class=comparison aria-label=\"Photograph comparison\"><div class=comparison-toolbar><div class=view-modes role=group aria-label=\"Comparison view\"></div><button id=inspect class=inspect-button type=button aria-controls=photo-stage><span class=inspect-icon aria-hidden=true></span><span id=inspect-label></span></button></div><p id=pan-help class=visually-hidden>Use + or − to zoom, 0 to fit, 1 for actual size, and the arrow keys to pan after zooming.</p><div id=photo-stage class=photo-stage aria-label=\"Preview inspection\"role=group aria-describedby=pan-help><div id=wipe-widget class=wipe-widget><div class=wipe-line></div><div class=wipe-handle aria-hidden=true><span class=\"chevron left\"></span><span class=\"chevron right\"></span></div><label for=wipe class=visually-hidden>Width of baseline in the wipe comparison</label><input id=wipe class=visually-hidden type=range min=0 max=100 value=50></div><div id=preview-status class=preview-status><p id=preview-message role=status></p><button id=preview-retry type=button>Retry preview</button></div></div><div class=inspection-toolbar><div class=zoom-controls role=group aria-label=\"Preview zoom\"><button id=zoom-out class=icon-button type=button aria-label=\"Zoom out\"title=\"Zoom out (−)\">−</button><output id=zoom-level aria-label=\"Preview magnification\"></output><button id=zoom-in class=icon-button type=button aria-label=\"Zoom in\"title=\"Zoom in (+)\">+</button><button id=zoom-fit type=button title=\"Fit preview (0)\">Fit</button><button id=zoom-actual type=button title=\"Actual size (1)\"aria-label=\"Actual size, one preview pixel per screen pixel\">1:1</button></div><span id=preview-detail>"), Le = /*#__PURE__*/ U("<button type=button aria-controls=photo-stage>"), Re = /*#__PURE__*/ U("<figure><div class=photo-window><img></div><figcaption class=photo-caption><span class=photo-key aria-hidden=true></span><span><span class=caption-role></span><span class=caption-label>"), Y = [
	{
		id: "pair",
		label: "Side by side"
	},
	{
		id: "wipe",
		label: "Wipe"
	},
	{
		id: "baseline",
		label: "Baseline"
	},
	{
		id: "candidate",
		label: "Revision"
	}
];
function X(e) {
	let t = e.view, n = () => t.inspecting ? "Exit inspection" : "Inspect", r = () => t.hasPair && !t.canWipe;
	return (() => {
		var i = Ie(), a = i.firstChild, o = a.firstChild, s = o.nextSibling, c = s.firstChild.nextSibling, l = a.nextSibling.nextSibling, u = l.firstChild, d = u.nextSibling, f = d.firstChild, p = f.nextSibling, m = l.nextSibling.firstChild, h = m.firstChild, g = h.nextSibling, _ = g.nextSibling, v = _.nextSibling, y = v.nextSibling, b = m.nextSibling;
		return G(o, H(he, {
			each: Y,
			children: (n) => (() => {
				var i = Le();
				return i.$$click = () => e.actions().changeMode(n.id), G(i, () => n.label), x((e) => {
					var a = n.id, o = t.mode === n.id, s = !t.hasPair || n.id === "wipe" && !t.canWipe, c = n.id === "wipe" && r() ? "Wipe requires matching frame geometry" : void 0;
					return a !== e.e && W(i, "data-view", e.e = a), o !== e.t && W(i, "aria-pressed", e.t = o), s !== e.a && (i.disabled = e.a = s), c !== e.o && W(i, "title", e.o = c), e;
				}, {
					e: void 0,
					t: void 0,
					a: void 0,
					o: void 0
				}), i;
			})()
		})), s.$$click = () => e.actions().inspect(), G(c, n), G(l, H(ze, {
			side: "baseline",
			get preview() {
				return t.a;
			},
			get hidden() {
				return t.mode === "candidate";
			}
		}), u), G(l, H(ze, {
			side: "candidate",
			get preview() {
				return t.b;
			},
			get hidden() {
				return t.mode === "baseline";
			}
		}), u), G(f, () => t.message), p.$$click = () => e.actions().retry(), h.$$click = () => e.actions().zoom(-1), G(g, () => t.zoom.readout), _.$$click = () => e.actions().zoom(1), v.$$click = () => e.actions().fit(), y.$$click = () => e.actions().actual(), G(b, () => t.detail), x((e) => {
			var r = n(), i = !t.hasPair && !t.inspecting, a = t.mode, o = t.busy, c = t.hasPair ? 0 : -1, f = t.mode !== "wipe" || !t.hasPair, m = !t.message, g = !t.retry, b = !t.zoom.canOut, x = !t.zoom.canIn, S = !t.zoom.canFit, C = t.zoom.actual, w = !t.zoom.canActual;
			return r !== e.e && W(s, "title", e.e = r), i !== e.t && (s.disabled = e.t = i), a !== e.a && W(l, "data-view", e.a = a), o !== e.o && W(l, "aria-busy", e.o = o), c !== e.i && W(l, "tabindex", e.i = c), f !== e.n && (u.hidden = e.n = f), m !== e.s && (d.hidden = e.s = m), g !== e.h && (p.hidden = e.h = g), b !== e.r && (h.disabled = e.r = b), x !== e.d && (_.disabled = e.d = x), S !== e.l && (v.disabled = e.l = S), C !== e.u && W(y, "aria-pressed", e.u = C), w !== e.c && (y.disabled = e.c = w), e;
		}, {
			e: void 0,
			t: void 0,
			a: void 0,
			o: void 0,
			i: void 0,
			n: void 0,
			s: void 0,
			h: void 0,
			r: void 0,
			d: void 0,
			l: void 0,
			u: void 0,
			c: void 0
		}), i;
	})();
}
function ze(e) {
	let t = e.side, n = () => e.preview, r = t === "baseline", i = r ? "Baseline preview" : "Revision preview";
	return (() => {
		var a = Re(), o = a.firstChild, s = o.firstChild, c = o.nextSibling, l = c.firstChild, u = l.nextSibling.firstChild, d = u.nextSibling;
		return Ce(a, `photo-pane ${t}-pane`), W(a, "aria-labelledby", `${t}-caption`), W(s, "id", `${t}-photo`), W(s, "draggable", !1), W(c, "id", `${t}-caption`), G(l, r ? "A" : "B"), G(u, r ? "Compared against" : "Revision"), W(d, "id", `${t}-label`), G(d, () => n().label), x((t) => {
			var r = e.hidden, o = n().label ? `${i}, ${n().label}` : i, c = n().url, l = !n().url, u = n().revision;
			return r !== t.e && (a.hidden = t.e = r), o !== t.t && W(s, "alt", t.t = o), c !== t.a && W(s, "src", t.a = c), l !== t.o && (s.hidden = t.o = l), u !== t.i && W(d, "title", t.i = u), t;
		}, {
			e: void 0,
			t: void 0,
			a: void 0,
			o: void 0,
			i: void 0
		}), a;
	})();
}
Se(["click"]);
// mcp/Review.tsx
var Be = /*#__PURE__*/ U("<div id=review><div class=review-heading><div class=review-name><h1 id=review-title></h1><p id=project-name></p></div><div class=revision-navigation role=group aria-label=\"Review revisions\"><span id=review-position aria-live=polite></span><div id=review-step-actions class=revision-controls><button id=review-previous class=icon-button type=button aria-label=\"Previous revision\"title=\"Previous revision\"><span class=\"chevron left\"aria-hidden=true></span></button><label for=review-items class=visually-hidden>Choose revision</label><select id=review-items></select><button id=review-next class=icon-button type=button aria-label=\"Next revision\"title=\"Next revision\"><span class=\"chevron right\"aria-hidden=true></span></button></div></div></div><p id=review-notice class=notice role=status></p><div class=review-workspace><section class=feedback aria-labelledby=review-feedback-heading><div class=feedback-heading><h2 id=review-feedback-heading tabindex=-1></h2><span id=review-state class=review-state role=status></span></div><label id=review-comment-label for=review-comment>Comment on this revision</label><textarea id=review-comment rows=3 placeholder=\"What do you like? What should change?\"aria-describedby=\"review-feedback-error review-draft-state\"></textarea><p id=review-recorded-comment class=recorded-comment></p><p id=review-feedback-error class=feedback-error role=alert></p><p id=review-draft-state class=draft-state></p><div class=feedback-actions><button id=review-summary-open class=primary type=button aria-haspopup=dialog></button><button id=share-feedback type=button></button></div><p id=share-status class=draft-state role=status>"), Ve = /*#__PURE__*/ U("<option>. ");
function He(e) {
	let t = e.view;
	return (() => {
		var n = Be(), r = n.firstChild, i = r.firstChild, a = i.firstChild, o = a.nextSibling, s = i.nextSibling.firstChild, c = s.nextSibling, l = c.firstChild, u = l.nextSibling.nextSibling, d = u.nextSibling, f = r.nextSibling, p = f.nextSibling, m = p.firstChild, h = m.firstChild, g = h.firstChild, _ = g.nextSibling, v = h.nextSibling, y = v.nextSibling, b = y.nextSibling, S = b.nextSibling, C = S.nextSibling, w = C.nextSibling, T = w.firstChild, E = T.nextSibling, D = w.nextSibling;
		return G(a, () => t.title), G(o, () => t.projectName), G(s, () => t.position), l.$$click = () => e.actions().select(t.index - 1), u.addEventListener("change", (t) => e.actions().select(Number(t.currentTarget.value))), G(u, H(ge, {
			get each() {
				return t.labels;
			},
			children: (e, n) => (() => {
				var r = Ve(), i = r.firstChild;
				return r.value = n, G(r, n + 1, i), G(r, e, null), x(() => r.selected = t.index === n), r;
			})()
		})), d.$$click = () => e.actions().select(t.index + 1), G(f, () => t.notice), G(p, H(X, {
			get view() {
				return e.comparison;
			},
			actions: () => e.actions().comparison
		}), m), G(g, () => t.submitted ? "Submitted feedback" : "Your feedback"), G(_, () => t.status), y.$$input = (t) => e.actions().changeComment(t.currentTarget.value), G(b, () => t.recordedComment), G(S, () => t.error), G(C, () => t.draftStatus), T.$$click = () => e.actions().openSummary(), G(T, () => t.submitted ? "View all feedback" : "Review & submit"), E.$$click = () => void e.actions().share(), G(E, () => t.shareLabel), G(D, () => t.shareStatus), x((r) => {
			var i = !e.active, a = !t.projectName, s = t.labels.length <= 1, p = t.index === 0 || t.saving, m = t.saving, h = t.index >= t.labels.length - 1 || t.saving, g = !t.notice, x = !t.status, C = t.submitted, w = t.invalid, O = t.submitted, k = !t.canEdit, A = !t.submitted, j = !t.error, M = !t.canSubmit, N = !t.canShare, P = t.shareDisabled, F = !t.shareStatus;
			return i !== r.e && (n.hidden = r.e = i), a !== r.t && (o.hidden = r.t = a), s !== r.a && (c.hidden = r.a = s), p !== r.o && (l.disabled = r.o = p), m !== r.i && (u.disabled = r.i = m), h !== r.n && (d.disabled = r.n = h), g !== r.s && (f.hidden = r.s = g), x !== r.h && (_.hidden = r.h = x), C !== r.r && (v.hidden = r.r = C), w !== r.d && W(y, "aria-invalid", r.d = w), O !== r.l && (y.hidden = r.l = O), k !== r.u && (y.disabled = r.u = k), A !== r.c && (b.hidden = r.c = A), j !== r.w && (S.hidden = r.w = j), M !== r.m && (T.disabled = r.m = M), N !== r.f && (E.hidden = r.f = N), P !== r.y && (E.disabled = r.y = P), F !== r.g && (D.hidden = r.g = F), r;
		}, {
			e: void 0,
			t: void 0,
			a: void 0,
			o: void 0,
			i: void 0,
			n: void 0,
			s: void 0,
			h: void 0,
			r: void 0,
			d: void 0,
			l: void 0,
			u: void 0,
			c: void 0,
			w: void 0,
			m: void 0,
			f: void 0,
			y: void 0,
			g: void 0
		}), x(() => y.value = t.comment), n;
	})();
}
Se(["click", "input"]);
// mcp/Studio.tsx
var Ue = /*#__PURE__*/ U("<section id=studio aria-labelledby=studio-title><div class=studio-hero><img id=studio-photo alt=\"Sea stacks and surf at dusk\"><div class=studio-caption><h1 id=studio-title>Photo studio</h1><span id=studio-photo-name></span></div></div><section id=brief-panel aria-labelledby=brief-heading hidden><h2 id=brief-heading>Edit brief</h2><label for=brief-text>Notes for this photograph</label><textarea id=brief-text rows=5 maxlength=16000 readonly></textarea><button id=save-brief class=primary type=button disabled>Save notes</button><button id=reload-brief type=button hidden>Discard edits and reload</button><p id=brief-status role=status></p></section><section id=project-panel aria-labelledby=project-heading hidden><div class=studio-section><h2 id=project-heading>Develop a photograph</h2></div><p id=project-help>Import a JPEG, PNG, TIFF, CR2, DNG or RAF up to 256 MiB. Quanta keeps a local copy of your original.</p><details id=photo-source open><summary id=photo-source-label hidden>Change photograph</summary><div class=project-actions><button type=button id=use-current-photo hidden>Edit this photo</button><button type=button id=choose-photo class=primary>Upload photo</button><input id=photo-upload type=file accept=.jpg,.jpeg,.png,.tif,.tiff,.dng,.cr2,.raf hidden></div><details id=import-options><summary>TIFF import options</summary><label for=source-interpretation>Interpret untagged TIFF as</label><select id=source-interpretation><option value>Use embedded profile</option><option value=srgb-v1>sRGB</option><option value=scene-linear-srgb-v1>Scene-linear sRGB</option><option value=display-linear-srgb-v1>Display-linear sRGB</option></select></details><label id=project-selector hidden>Studio project<select id=project-choice></select></label></details><p id=project-progress role=status></p><div id=project-controls hidden><label for=edit-brief>Editing brief</label><textarea id=edit-brief maxlength=4000 rows=3 placeholder=\"Lift the shadows and keep the warmth in the sky.\"></textarea><div class=project-actions><button id=develop-brief class=primary type=button>Develop from brief</button><button id=check-candidates type=button>Check for reviews</button></div><p id=agent-progress role=status hidden></p><details id=quick-adjust><summary>Adjust exposure and color directly</summary><label for=edit-exposure>Exposure <output id=exposure-value for=edit-exposure>+0.35 EV</output></label><input id=edit-exposure type=range min=-4 max=4 step=0.05 value=0.35><label for=edit-saturation>Saturation <output id=saturation-value for=edit-saturation>100%</output></label><input id=edit-saturation type=range min=0 max=200 step=1 value=100><button id=adjust-photo type=button>Compare adjustment</button></details><div id=project-reviews></div><button id=export-head type=button>Export saved version</button></div></section><p id=photo-status class=notice role=status hidden></p><button id=open-original type=button hidden>Open file in desktop</button><section aria-labelledby=recent-heading><div class=studio-section><h2 id=recent-heading>Recent reviews</h2><button id=refresh-library type=button>Refresh</button></div><div id=studio-reviews></div><button id=toggle-reviews type=button aria-controls=studio-reviews></button></section><section aria-labelledby=workflow-heading><div class=studio-section><h2 id=workflow-heading>Photographic workflows</h2></div><label for=workflow-choice class=visually-hidden>Choose a photographic workflow</label><select id=workflow-choice></select><p id=workflow-description></p><details id=workflow-details><summary>Review guidance</summary><p id=workflow-guidance></p></details><button id=workflow-draft type=button>"), We = /*#__PURE__*/ U("<button type=button>"), Ge = /*#__PURE__*/ U("<p>Ask Quanta to compare revisions. Your comparisons will appear here."), Ke = /*#__PURE__*/ U("<button type=button><small> · <!> "), qe = /*#__PURE__*/ U("<option>");
function Je(e) {
	let t = e.view;
	return (() => {
		var n = Ue(), r = n.firstChild, i = r.firstChild, a = r.nextSibling.nextSibling, o = a.firstChild.nextSibling.nextSibling.nextSibling.nextSibling.firstChild.nextSibling.nextSibling.nextSibling.nextSibling.nextSibling, s = a.nextSibling.nextSibling.nextSibling, c = s.firstChild.nextSibling, l = c.nextSibling, u = s.nextSibling.firstChild.nextSibling.nextSibling, d = u.nextSibling, f = d.nextSibling, p = f.firstChild.nextSibling, m = f.nextSibling;
		return G(o, H(he, {
			get each() {
				return e.project.reviews;
			},
			children: (t) => (() => {
				var n = We();
				return n.$$click = () => e.actions().project.openReview(t.id), G(n, () => t.title || "Open comparison"), n;
			})()
		})), G(c, H(he, {
			get each() {
				return t.visibleReviews;
			},
			get fallback() {
				return Ge();
			},
			children: (t) => (() => {
				var n = Ke(), r = n.firstChild, i = r.firstChild, a = i.nextSibling;
				return a.nextSibling, n.$$click = () => e.actions().resumeReview(t), G(n, () => t.title || "Photo review", r), G(r, () => t.projectName, i), G(r, () => t.count, a), G(r, () => t.count === 1 ? "comparison" : "comparisons", null), n;
			})()
		})), l.$$click = () => e.actions().toggleReviews(), G(l, (() => {
			var e = ve(() => !!t.allReviews);
			return () => e() ? "Show fewer reviews" : `Show all ${t.reviews.length} reviews`;
		})()), u.addEventListener("change", (t) => e.actions().selectWorkflow(t.currentTarget.value)), G(u, H(he, {
			get each() {
				return t.workflows;
			},
			children: (e) => (() => {
				var n = qe();
				return G(n, () => e.name), x(() => n.selected = e.uri === t.workflow), x(() => n.value = e.uri), n;
			})()
		})), G(d, () => t.workflowDescription), G(p, () => t.workflowGuidance), m.$$click = () => e.actions().useWorkflow(), G(m, () => t.workflowAction), x((r) => {
			var a = !e.active, o = t.busy || void 0, s = e.examplePhoto, c = t.allReviews, u = t.reviews.length <= 4, d = !t.workflowGuidance, p = !t.canUseWorkflow;
			return a !== r.e && (n.hidden = r.e = a), o !== r.t && W(n, "aria-busy", r.t = o), s !== r.a && W(i, "src", r.a = s), c !== r.o && W(l, "aria-expanded", r.o = c), u !== r.i && (l.hidden = r.i = u), d !== r.n && (f.hidden = r.n = d), p !== r.s && (m.disabled = r.s = p), r;
		}, {
			e: void 0,
			t: void 0,
			a: void 0,
			o: void 0,
			i: void 0,
			n: void 0,
			s: void 0
		}), n;
	})();
}
Se(["click"]);
// review/feedback.ts
var Ye = 4096, Xe = new TextEncoder(), Ze = new TextDecoder("utf-8", { ignoreBOM: !0 });
function Qe(e) {
	return Ze.decode(Xe.encode(e));
}
function $e(e) {
	return Xe.encode(e).length;
}
function et(e, t) {
	return `quanta-review-draft:${e}:${t}`;
}
function tt(e, t) {
	try {
		let n = JSON.parse(localStorage.getItem(e) ?? "null");
		if (!n || !Array.isArray(n.comments)) return {};
		let r = new Set(t.items.map(({ id: e }) => e)), i = new Map(n.comments.filter((e) => Array.isArray(e) && r.has(e[0]) && typeof e[1] == "string").map(([e, t]) => [e, Qe(t)])), a = t.items.findIndex(({ id: e }) => e === n.item);
		return {
			comments: i,
			index: Math.max(0, a)
		};
	} catch {
		return {};
	}
}
function nt(e, t, n) {
	try {
		return localStorage.setItem(e, JSON.stringify({
			item: t,
			comments: [...n]
		})), !0;
	} catch {
		return !1;
	}
}
function rt(e) {
	try {
		localStorage.removeItem(e);
	} catch {}
}
function it(e, t) {
	return e.items.map(({ id: e }) => ({
		item_id: e,
		comment: t.get(e) ?? ""
	}));
}
function at(e) {
	let t = new Date(e?.submitted_at_ms ?? NaN);
	return e?.submitted_at_ms && Number.isFinite(t.valueOf()) ? new Intl.DateTimeFormat(void 0, {
		dateStyle: "medium",
		timeStyle: "short"
	}).format(t) : "";
}
// review-link.js
var ot = "#review?", st = /^[0-9a-f]{64}$/;
function ct(e) {
	return e === "#review" || e.startsWith(ot);
}
function lt(e) {
	if (!ct(e)) return null;
	let t = new URLSearchParams(e.slice(8)), n = t.get("project"), r = t.get("name"), i = t.get("revision"), a = t.get("review");
	if (!n || !st.test(n) || !r || r.length > 1024 || i !== null && !st.test(i) || a !== null && (!st.test(a) || i !== null) || [
		"project",
		"name",
		"revision",
		"review"
	].some((e) => t.getAll(e).length > 1)) throw Error("This review link is incomplete or invalid. Ask for a new link.");
	return a ? {
		projectId: n,
		name: r,
		reviewId: a
	} : {
		projectId: n,
		name: r,
		revision: i
	};
}
// mcp/bridge.js
var ut = "2026-01-26", dt = "quanta/reviewToken", ft = "quanta/reviewSubmission", pt = ["inline", "fullscreen"], mt = 5e3, ht = 6e4, gt = 16e3, Z = (e) => typeof e == "object" && !!e && !Array.isArray(e), _t = (e) => typeof e == "string" || Number.isInteger(e);
function vt(e) {
	if (!Z(e?._meta) || !Object.hasOwn(e._meta, dt)) return e;
	let { [dt]: t, ...n } = e._meta;
	return {
		...e,
		_meta: n
	};
}
function yt(e) {
	let { url: t, fragment: n, project_id: r, project_name: i, review: a } = e ?? {};
	if (typeof n != "string" || t !== `https://quantaedit.com/studio/local${n}` || !n.startsWith("#review?") || !a?.id) return null;
	try {
		let e = lt(n);
		if (new URLSearchParams(n.slice(8)).size === 3 && e?.reviewId === a.id && e.projectId === r && e.name === i && !/[\\/]/.test(i)) return t;
	} catch {
		return null;
	}
	return null;
}
function bt(e, t) {
	if (!Z(e) || e.version !== 1 || e.review_id !== t.reviewId || e.project_id !== t.projectId || !Array.isArray(e.comments) || e.comments.length !== t.itemIds.length) return null;
	let n = [];
	for (let [r, i] of e.comments.entries()) {
		if (i?.item_id !== t.itemIds[r] || typeof i.comment != "string") return null;
		i.comment.trim() && n.push({
			item_id: i.item_id,
			comment: i.comment
		});
	}
	return {
		project_id: t.projectId,
		review_id: t.reviewId,
		comments: n
	};
}
function xt(e) {
	let { comments: t, ...n } = e, r = [], i = gt;
	for (let e of t) {
		if (i -= JSON.stringify(e).length, i < 0) break;
		r.push(e);
	}
	return {
		...n,
		comments: r,
		...r.length < t.length ? { comments_omitted: t.length - r.length } : {}
	};
}
function St(e) {
	let t = [`Feedback was saved to Quanta review ${e.review_id}.`];
	for (let { item_id: n, comment: r } of e.comments) t.push(`Item ${n}: ${r}`);
	return e.comments_omitted && t.push("Use quanta_review_read to retrieve all saved feedback."), !e.comments.length && !e.comments_omitted && t.push("No comments were entered."), t.join("\n\n");
}
function Ct({ onToolResult: e, onToolCancelled: t, onHostContext: n, onStatus: r, onResourceUpdated: i } = {}) {
	let a = window.parent, o = /* @__PURE__ */ new Map(), s = 1, c, l = {}, u = {}, d = "connecting", f, p = !1, m = !1, h, g, _, v, y;
	function b() {
		return Z(l.message?.text) ? Z(l.experimental?.["openai/message"]) ? "draft" : "send" : null;
	}
	function x() {
		let e = b();
		r?.({
			state: d,
			canShareFeedback: e !== null,
			shareMode: e,
			canOpenFile: Z(l.experimental?.["openai/files"]) && Z(l.serverTools),
			canReadFile: Z(l.experimental?.["openai/resource"]),
			canOpenLink: Z(l.openLinks),
			canExpand: N("fullscreen")
		});
	}
	function S(e, t = c) {
		a.postMessage({
			jsonrpc: "2.0",
			...e
		}, !t || t === "null" ? "*" : t);
	}
	function C(e, t, n = ht) {
		let r = s++;
		return new Promise((i, a) => {
			let s = setTimeout(() => {
				o.delete(r), a(/* @__PURE__ */ Error("The chat host did not respond in time."));
			}, n);
			o.set(r, {
				timer: s,
				resolve: i,
				reject: a
			});
			try {
				S({
					id: r,
					method: e,
					params: t
				});
			} catch (e) {
				clearTimeout(s), o.delete(r), a(e);
			}
		});
	}
	function w(e) {
		g && c && h && S({
			id: s++,
			method: "resources/unsubscribe",
			params: { uri: h.resourceUri }
		}), window.removeEventListener("message", A), window.removeEventListener("resize", E), _?.disconnect(), v !== void 0 && window.cancelAnimationFrame(v);
		for (let { timer: e, reject: t } of o.values()) clearTimeout(e), t(/* @__PURE__ */ Error("The review connection closed."));
		o.clear(), c = void 0, l = {}, u = {}, f = void 0, d = e, x();
	}
	function T(e, t, n) {
		if (!(!Number.isFinite(e) || e < 1)) return Math.min(Math.ceil(e), Number.isFinite(t) && t > 0 ? Math.max(1, Math.floor(t)) : n, n);
	}
	function E() {
		v === void 0 && c && (v = window.requestAnimationFrame(() => {
			if (v = void 0, u.displayMode === "fullscreen") return;
			let { width: e, height: t, maxWidth: n, maxHeight: r } = u.containerDimensions ?? {}, i = {};
			Number.isFinite(e) || (i.width = T(window.innerWidth, n, 1600)), Number.isFinite(t) || (i.height = T(document.body.getBoundingClientRect().height, r, 900));
			let a = `${i.width}:${i.height}`;
			(i.width || i.height) && a !== y && (y = a, S({
				method: "ui/notifications/size-changed",
				params: i
			}));
		}));
	}
	function D(e) {
		Object.hasOwn(e, "openai/modelContext") && (p = !0), e.theme && e.theme !== u.theme && !Object.hasOwn(e, "styles") && (u = {
			...u,
			styles: void 0
		}), u = {
			...u,
			...e
		}, n?.(u), E();
	}
	function O(e, t, n = !1) {
		if (t !== f || t.feedback) return;
		let r = bt(e, t);
		if (!r || (t.feedback = xt(r), n && p)) return;
		let i = l.updateModelContext, a = {};
		if (Z(i?.structuredContent) && (a.structuredContent = { quanta_review_feedback: t.feedback }), Z(i?.text)) {
			let e = {
				type: "text",
				text: St(t.feedback)
			};
			Z(l.experimental?.["openai/modelContext"]) && (e._meta = {
				"openai/title": "Review feedback",
				"openai/group": { title: "Quanta" }
			}), a.structuredContent && (e.annotations = { audience: ["assistant"] }), a.content = [e];
		}
		Object.keys(a).length && C("ui/update-model-context", a).catch(() => {});
	}
	function k(t) {
		if (f || !Z(t)) return;
		if (t.structuredContent?.studio === !0 && !t.isError) {
			m = !0, h = t.structuredContent.file, e?.(t);
			return;
		}
		let { review: n, project_id: r } = t.structuredContent ?? {};
		if (!t.isError && typeof n?.id == "string" && typeof r == "string" && Array.isArray(n.items)) {
			let e = t._meta?.[dt];
			f = {
				reviewId: n.id,
				projectId: r,
				itemIds: n.items.map((e) => e?.id),
				token: typeof e == "string" && e.length > 0 ? e : null,
				fallback: yt(t.structuredContent),
				feedback: null
			}, O(t._meta?.[ft], f, !0);
		}
		f?.token || (d = "read-only"), x(), e?.(vt(t));
	}
	function A(e) {
		if (e.source !== a || c !== void 0 && e.origin !== c) return;
		let n = e.data;
		if (Z(n) && n.jsonrpc === "2.0") {
			if (!Object.hasOwn(n, "method")) {
				let t = o.get(n.id), r = Object.hasOwn(n, "result"), i = Z(n.error) && Number.isInteger(n.error.code) && typeof n.error.message == "string";
				if (!t || r === i || r && Object.hasOwn(n, "error")) return;
				clearTimeout(t.timer), o.delete(n.id), i ? t.reject(/* @__PURE__ */ Error("The chat host rejected the request.")) : t.resolve({
					result: n.result,
					origin: e.origin
				});
			} else if (c !== void 0 && typeof n.method == "string") {
				if (_t(n.id)) n.method === "ping" || n.method === "ui/resource-teardown" ? (S({
					id: n.id,
					result: {}
				}), n.method === "ui/resource-teardown" && w("closed")) : S({
					id: n.id,
					error: {
						code: -32601,
						message: "Method not found"
					}
				});
				else if (!Object.hasOwn(n, "id")) switch (n.method) {
					case "notifications/resources/updated":
						h && n.params?.uri === h.resourceUri && i?.();
						break;
					case "ui/notifications/tool-result":
						k(n.params);
						break;
					case "ui/notifications/host-context-changed":
						Z(n.params) && (D(n.params), x());
						break;
					case "ui/notifications/tool-cancelled": f || (d = "read-only", x(), t?.());
				}
			}
		}
	}
	async function j() {
		if (d === "connecting") {
			if (x(), a === window) w("read-only");
			else {
				window.addEventListener("message", A);
				try {
					let e = await C("ui/initialize", {
						protocolVersion: ut,
						appInfo: {
							name: "Quanta Review",
							version: "1.0.0"
						},
						appCapabilities: { availableDisplayModes: pt }
					}, mt);
					if (d !== "connecting") return;
					let { result: t, origin: n } = e;
					if (t?.protocolVersion !== ut || !Z(t.hostCapabilities) || typeof t.hostInfo?.name != "string" || typeof t.hostInfo.version != "string" || !Z(t.hostContext) || !n) throw Error("Invalid MCP Apps initialize result");
					c = n, l = t.hostCapabilities, d = Z(l.serverTools) ? "ready" : "read-only", S({ method: "ui/notifications/initialized" }), D(t.hostContext), x(), window.addEventListener("resize", E), typeof ResizeObserver == "function" && (_ = new ResizeObserver(E), _.observe(document.documentElement), _.observe(document.body));
				} catch {
					d !== "closed" && w("read-only");
				}
			}
		}
	}
	async function M(e, t) {
		if (d !== "ready" || !f?.token) throw Error("Open local Studio to continue this review.");
		let n = f, { result: r } = await C("tools/call", {
			name: e,
			arguments: {
				...t,
				token: n.token
			}
		});
		if (!Z(r)) throw Error("The chat host returned an invalid review response.");
		return r.isError || O(r.structuredContent?.submission, n), vt(r);
	}
	function N(e) {
		return pt.includes(e) && Array.isArray(u.availableDisplayModes) && u.availableDisplayModes.includes(e);
	}
	return queueMicrotask(j), {
		workflowContext(e) {
			m && Z(l.experimental?.["openai/modelContext"]) && Z(l.updateModelContext?.structuredContent) && C("ui/update-model-context", { structuredContent: {
				workflow: e.uri,
				title: e.name
			} }).catch(() => {});
		},
		async project(e, t = {}) {
			if (!m || !Z(l.serverTools)) throw Error("Open the studio in a host with access to the local Quanta server.");
			let { result: n } = await C("tools/call", {
				name: "quanta_studio_project",
				arguments: {
					...t,
					action: e
				}
			}, 18e4);
			if (n?.isError || !Z(n)) throw Error(n?.structuredContent?.error?.message || "The project operation failed.");
			return e === "adjust" || e === "review" ? (f = void 0, d = "ready", k(n), n.structuredContent) : e === "preview" ? n.content?.find((e) => e.type === "image") : n.structuredContent;
		},
		async sendBrief(e) {
			if (!m || !b()) throw Error("This host cannot send a brief. Use the direct adjustments below.");
			let t = {
				role: "user",
				content: [{
					type: "text",
					text: e
				}]
			};
			Z(l.experimental?.["openai/message"]) && (t._meta = { "openai/message": {
				target: "active",
				send: !0
			} });
			let { result: n } = await C("ui/message", t);
			if (!Z(n) || n.isError) throw Error("The host could not send the brief. Your text is still here.");
		},
		async openDelivery(e) {
			if (!m || !Z(l.experimental?.["openai/files"])) throw Error("Opening files is unavailable in this host.");
			await C("openai/files/open", { path: e });
		},
		async library() {
			if (!m) throw Error("Open the Quanta sidebar to browse reviews.");
			let { result: e } = await C("tools/call", {
				name: "quanta_studio",
				arguments: {}
			});
			if (!e.structuredContent?.studio) throw Error("Could not refresh reviews.");
			return f = void 0, d = Z(l.serverTools) ? "ready" : "read-only", x(), e.structuredContent;
		},
		async resume(e, t) {
			if (!m || f) throw Error("Open the review library first.");
			let { result: n } = await C("tools/call", {
				name: "quanta_review_resume",
				arguments: {
					project: e,
					id: t
				}
			});
			if (n.isError) throw Error("This review is no longer available. Reopen it from the project.");
			k(n);
		},
		async openOriginal() {
			if (!h || !Z(l.experimental?.["openai/files"])) throw Error("This host cannot open local files.");
			let e = (await C("tools/call", {
				name: "quanta_opened_file",
				arguments: {}
			})).result?.structuredContent?.path;
			if (!e) throw Error("The host did not grant access to this local file.");
			await C("openai/files/open", { path: e });
		},
		async saveBrief(e, t) {
			if (!h || !t || !h.name.toLowerCase().endsWith(".quantabrief")) throw Error("This brief is read-only.");
			let { result: n } = await C("openai/resources/write", {
				uri: h.resourceUri,
				text: e,
				ifMatch: t
			});
			if (n.outcome !== "saved") throw Error("The file changed. Your edits are still here. Copy them before reloading.");
		},
		async photo() {
			if (!m || !h || !Z(l.experimental?.["openai/resource"])) throw Error("Photo previews require file access from the host.");
			let e = h.resourceUri;
			g ||= C("resources/subscribe", { uri: e }).catch(() => {});
			let t = h.name.toLowerCase().endsWith(".quantabrief"), { result: n } = await C("resources/read", {
				uri: e,
				_meta: { "openai/resource": { representation: t ? "text" : "blob" } }
			});
			if (t) {
				let t = n.contents?.find((t) => t.uri === e && typeof t.text == "string");
				if (!t || t.text.length > 16e3) throw Error("This brief cannot be displayed. Use a text file of up to 16,000 characters.");
				let r = t._meta?.["openai/resource"], i = r?.writable === !0 && typeof r.etag == "string" ? r.etag : null;
				return {
					text: t.text,
					version: i
				};
			}
			let r = n.contents?.find((t) => t.uri === e && typeof t.blob == "string");
			if (!r || r.blob.length > 33554432) throw Error("This photo is too large or unavailable for an embedded preview.");
			let i = r.blob.startsWith("/9j/") ? "image/jpeg" : r.blob.startsWith("iVBORw0KGgo") ? "image/png" : null;
			if (!i) throw Error("Choose a JPEG or PNG photograph for preview.");
			return "data:" + i + ";base64," + r.blob;
		},
		async draftWorkflow(e, t) {
			let n = b();
			if (!m || !n) throw Error("This host cannot add a workflow to chat.");
			let r = e.uri.slice(19), i = "Use Quanta’s " + e.name + " workflow (" + r + ") on " + (h && !h.name.toLowerCase().endsWith(".quantabrief") ? h.name : "my photograph") + ". Show me the candidate alongside the original before saving.", a = {
				type: "text",
				text: t ? i + "\n\nPhotographer’s brief:\n" + t : i
			};
			n === "draft" && (a._meta = { "openai/title": e.name });
			let o = [a];
			h && Z(l.message?.resourceLink) && o.push({
				type: "resource_link",
				uri: h.resourceUri,
				name: h.name
			});
			let s = {
				role: "user",
				content: o
			};
			n === "draft" && (s._meta = { "openai/message": {
				target: "active",
				send: !1
			} });
			let { result: c } = await C("ui/message", s);
			if (!Z(c) || c.isError) throw Error("The host could not add this workflow to chat.");
		},
		loadPreview(e) {
			return f?.itemIds.includes(e) ? M("quanta_review_app_preview", { item_id: e }) : Promise.reject(/* @__PURE__ */ Error("This comparison is unavailable."));
		},
		submit(e) {
			return M("quanta_review_app_submit", { comments: e });
		},
		async shareFeedback(e) {
			let t = b();
			if (!f?.feedback || e?.review_id !== f.reviewId || !t) throw Error("Sharing the saved feedback is unavailable in this chat.");
			let n = {
				role: "user",
				content: [{
					type: "text",
					text: St(f.feedback)
				}]
			};
			t === "draft" && (n._meta = { "openai/message": {
				target: "active",
				send: !1
			} });
			let { result: r } = await C("ui/message", n);
			if (!Z(r) || r.isError) throw Error("The chat host did not accept the saved feedback.");
		},
		async openViewer(e) {
			let t = f?.fallback;
			if (!t || t !== e || !Z(l.openLinks)) throw Error("Open the local Studio link directly.");
			let { result: n } = await C("ui/open-link", { url: t });
			if (!Z(n) || n.isError) throw Error("The chat host did not open the Studio link.");
		},
		async requestDisplayMode(e) {
			if (!c || !N(e)) throw Error("That display mode is unavailable in this chat.");
			let { result: t } = await C("ui/request-display-mode", { mode: e });
			if (!pt.includes(t?.mode)) throw Error("The chat host did not change the display mode.");
			return D({ displayMode: t.mode }), t.mode;
		},
		stop() {
			d !== "closed" && w("closed");
		}
	};
}
// mcp/project.js
var Q = (e) => document.getElementById(e), wt = "quanta/studio/active", Tt = (e, t) => "quanta/studio/" + e + "/" + t;
function Et(e) {
	try {
		return localStorage.getItem(e);
	} catch {
		return null;
	}
}
function Dt(e, t) {
	try {
		t == null ? localStorage.removeItem(e) : localStorage.setItem(e, t);
	} catch {}
}
function Ot(e) {
	let t = "";
	for (let n = 0; n < e.length; n += 8192) t += String.fromCharCode(...e.subarray(n, n + 8192));
	return btoa(t);
}
function kt(e, { backToStudio: t, onProjectChange: n, setView: r }) {
	let i, a, o, s, c, l, u = !1, d = !1, f, p, m = {}, h = 0, g, _ = Q("edit-brief"), v = Q("project-choice"), y = Q("export-dialog"), b = (e) => {
		Q("project-progress").textContent = e;
	}, x = (e) => {
		Q("agent-progress").textContent = e, Q("agent-progress").hidden = !e;
	};
	function S() {
		for (let e of [
			"use-current-photo",
			"choose-photo",
			"project-choice",
			"edit-brief",
			"check-candidates",
			"adjust-photo",
			"export-head",
			"delivery-download",
			"delivery-open",
			"export-format",
			"export-profile",
			"export-create",
			"export-close"
		]) Q(e).disabled = u;
		Q("develop-brief").disabled = u || !m.canShareFeedback || !_.value.trim(), r("project", "decision", "busy", u), Q("project-panel").setAttribute("aria-busy", String(u));
	}
	async function C(e, t = b, n) {
		if (!u) {
			u = !0, S();
			try {
				await e();
			} catch (e) {
				t(e.message || "Could not complete this action. Try again.");
				return;
			} finally {
				u = !1, S(), D();
			}
			n?.focus();
		}
	}
	async function w() {
		let { projects: t } = await e.project("list");
		return v.replaceChildren(new Option("Choose a project", ""), ...t.map((e) => new Option(e.name, e.id))), v.value = i?.id ?? "", Q("project-selector").hidden = !t.length, t;
	}
	function T() {
		clearTimeout(f), f = void 0;
	}
	function E(e) {
		p = e, i && Dt(Tt(i.id, "pending"), e ? JSON.stringify(e) : null), T();
	}
	function D() {
		T(), i && p && d && !u && !document.hidden && (Date.now() - p.started > 6e5 ? x("Your brief was sent. Choose Check for reviews to look for the result.") : f = setTimeout(() => {
			C(async () => {
				await A(!0);
			}, x);
		}, 4e3));
	}
	function O() {
		r("project", "reviews", i?.reviews ?? []);
	}
	async function k(t) {
		let r = i?.id !== t.id;
		if (i = t, Dt(wt, t.id), r) {
			g = null, _.value = Et(Tt(t.id, "brief")) || "";
			try {
				p = JSON.parse(Et(Tt(t.id, "pending")));
			} catch {
				p = null;
			}
			x(p ? "Brief sent. Waiting for a comparison…" : "");
		}
		if (v.value = t.id, Q("choose-photo").classList.remove("primary"), n(), Q("project-heading").textContent = "Develop photograph", Q("photo-source-label").hidden = !1, r && (Q("photo-source").open = !1), Q("project-help").textContent = t.width + " × " + t.height + " pixels · Original preserved", Q("choose-photo").textContent = "Upload another photo", Q("project-controls").hidden = !1, O(), S(), !o?.name.toLowerCase().endsWith(".quantabrief")) {
			Q("studio-title").textContent = "Saved photograph", Q("studio-photo-name").textContent = t.name;
			let n = Q("studio-photo");
			n.parentElement.dataset.file = "", n.hidden = !0;
			let r = ++h;
			try {
				let i = await e.project("preview", {
					id: t.id,
					revision: t.head
				});
				r === h && i?.mimeType === "image/png" && (n.src = "data:image/png;base64," + i.data, n.alt = "Saved version of " + t.name, n.hidden = !1);
			} catch {}
		}
		D();
	}
	async function A(t) {
		if (!i) return;
		let n = await e.project("state", { id: i.id }), r = p && n.reviews.find((e) => !p.known.includes(e.id));
		i = n, O(), r ? (await e.project("review", {
			id: n.id,
			review: r.id
		}), E(null), x("")) : t || b(n.reviews.length ? "Project reviews are up to date." : "No comparison is ready yet.");
	}
	async function j(t) {
		if (!t) return;
		if (!t.size || t.size > 268435456) throw Error("Choose a photograph of up to 256 MiB.");
		b("Uploading " + t.name + "…");
		let n = await e.project("begin", {
			name: t.name,
			size: t.size
		});
		try {
			for (let r = 0; r < t.size;) {
				let i = await t.slice(r, r + n.chunkSize).arrayBuffer(), a = r + i.byteLength;
				if ((await e.project("append", {
					id: n.id,
					offset: r,
					data: Ot(new Uint8Array(i))
				})).offset !== a) throw Error("The upload was interrupted. Choose the file again.");
				r = a, b("Uploading " + t.name + " · " + Math.round(100 * r / t.size) + "%");
			}
			b("Developing the original preview…");
			let r = { id: n.id };
			/\.tiff?$/i.test(t.name) && Q("source-interpretation").value && (r.interpretation = Q("source-interpretation").value);
			let i = await e.project("finish", r);
			await w(), await k(i), b("Photo imported. Describe the edit or adjust the photograph directly.");
		} catch (t) {
			throw await e.project("cancel", { id: n.id }).catch(() => {}), t;
		}
	}
	Q("use-current-photo").onclick = () => C(async () => {
		b("Importing this photograph…");
		let t = await e.project("import_file");
		await w(), await k(t), b("Photo imported. Describe the edit below.");
	}, b, _), Q("choose-photo").onclick = () => Q("photo-upload").click(), Q("photo-upload").onchange = (e) => {
		let t = e.target.files[0];
		e.target.value = "", t && C(() => j(t), b, _);
	}, v.onchange = () => {
		let t = v.value;
		t ? C(async () => {
			b(""), await k(await e.project("state", { id: t }));
		}) : v.value = i?.id || "";
	}, _.oninput = () => {
		i && Dt(Tt(i.id, "brief"), _.value), S();
	}, Q("develop-brief").onclick = () => C(async () => {
		let t = await e.project("state", { id: i.id }), n = _.value.trim();
		if (!n) return;
		let r = [
			"Develop this photograph using the local Quanta MCP tools. Its existing document is " + JSON.stringify(t.document) + ".",
			"Photographer’s brief:\n" + n,
			"Start from retained revision " + (g || t.head) + ". Keep the original and saved head intact.",
			"Create and label an edited candidate, then call quanta_review_create with the candidate and its baseline in this document. The photographer will compare, approve and export in Quanta Studio."
		].join("\n\n");
		await e.sendBrief(r), g = null, E({
			known: t.reviews.map((e) => e.id),
			started: Date.now()
		}), x("Brief sent. Your comparison will open here when it is ready.");
	}, x), Q("check-candidates").onclick = () => C(() => A(!1)), Q("edit-exposure").oninput = (e) => {
		let t = Number(e.target.value);
		Q("exposure-value").textContent = (t >= 0 ? "+" : "") + t.toFixed(2) + " EV";
	}, Q("edit-saturation").oninput = (e) => {
		Q("saturation-value").textContent = e.target.value + "%";
	}, Q("adjust-photo").onclick = () => C(async () => {
		b("Rendering your comparison…"), await e.project("adjust", {
			id: i.id,
			baseline: g || i.head,
			exposure: Number(Q("edit-exposure").value),
			saturation: Number(Q("edit-saturation").value) / 100
		}), g = null, E(null), x(""), b("");
	});
	let M = (e) => r("project", "decision", "status", e);
	function N() {
		let e = !!(a && a.revision === i.head);
		r("project", "decision", {
			active: !!a,
			saved: e,
			description: a ? a.label + (e ? " is saved. You can export it at full resolution." : " is ready to save or export. Your original stays available.") : ""
		});
	}
	let P = () => C(async () => {
		i = await e.project("save", {
			id: i.id,
			revision: a.revision,
			expectedHead: a.expectedHead
		}), a.expectedHead = i.head, M("Revision saved. You can now export the full-resolution photograph."), N();
	}, M), F = () => {
		if (u || !a) return;
		let e = a.revision, n = Q("review-comment").value.trim() || Q("review-recorded-comment").textContent.trim();
		t().then(() => {
			_.value = n || "", Dt(Tt(i.id, "brief"), _.value), g = e, b("Describe the next change to this candidate."), _.focus(), S();
		});
	};
	function I() {
		s = void 0, c && URL.revokeObjectURL(c), c = void 0, Q("delivery").hidden = !0, Q("delivery-link").hidden = !0, Q("delivery-link").removeAttribute("href"), Q("delivery-download").hidden = !1, Q("export-status").textContent = "";
	}
	for (let e of ["export-format", "export-profile"]) Q(e).onchange = I;
	y.addEventListener("close", I);
	function ee(e, t) {
		l = e, I(), Q("export-source").textContent = i.name + " · " + t, y.showModal();
	}
	let te = () => ee(a.revision, a.label);
	Q("export-head").onclick = () => ee(i.head, "Saved version");
	let L = (e) => {
		Q("export-status").textContent = e;
	};
	return Q("export-close").onclick = () => {
		u || y.close();
	}, y.addEventListener("cancel", (e) => {
		u && e.preventDefault();
	}), Q("export-create").onclick = () => C(async () => {
		I(), L("Rendering the full-resolution export…");
		let t = Q("export-format").value;
		s = await e.project("export", {
			id: i.id,
			revision: l,
			format: t,
			profile: Q("export-profile").value
		}), Q("delivery").hidden = !1, Q("delivery-open").hidden = !m.canOpenFile, Q("delivery-download").hidden = s.size > 268435456, Q("delivery-link").hidden = !0, Q("delivery-name").textContent = s.filename + " · " + s.width + " × " + s.height + " pixels", Q("delivery-path").textContent = s.path, L("Export saved on your computer.");
	}, L), Q("delivery-open").onclick = () => C(() => e.openDelivery(s.path), L), Q("delivery-download").onclick = () => C(async () => {
		let t = [], n = 0;
		for (; n < s.size;) {
			let r = await e.project("download", {
				id: i.id,
				delivery: s.delivery,
				offset: n
			}), a = Uint8Array.from(atob(r.data), (e) => e.charCodeAt(0));
			if (!a.length || r.size !== s.size || n + a.length > s.size) throw Error("The export changed. Export this version again.");
			t.push(a), n += a.length, L("Preparing download · " + Math.round(100 * n / s.size) + "%");
		}
		c && URL.revokeObjectURL(c);
		let r = {
			jpg: "image/jpeg",
			png: "image/png",
			tif: "image/tiff"
		}[s.filename.split(".").pop()];
		c = URL.createObjectURL(new Blob(t, { type: r }));
		let a = Q("delivery-link");
		a.href = c, a.download = s.filename, a.hidden = !1, Q("delivery-download").hidden = !0, L("Download ready."), a.focus();
	}, L), document.addEventListener("visibilitychange", D), {
		actions: {
			openReview: (t) => C(() => e.project("review", {
				id: i.id,
				review: t
			})),
			approve: P,
			export: te,
			refine: F
		},
		hasProject() {
			return !!i;
		},
		useWorkflow(e) {
			i && (_.value = e.name + ". " + e.description, Dt(Tt(i.id, "brief"), _.value), _.focus(), S());
		},
		showStudio(t) {
			d = !0, t && t.resourceUri !== o?.resourceUri && (i = void 0, E(null), Q("project-controls").hidden = !0, Q("photo-source-label").hidden = !0, Q("photo-source").open = !0, b(""), x("")), o = t, Q("use-current-photo").hidden = !t || !/\.(jpe?g|png)$/i.test(t.name), a = null, N(), Q("project-panel").hidden = !1, C(async () => {
				let n = await w(), r = i?.id || !t && Et(wt);
				r && n.some((e) => e.id === r) && await k(await e.project("state", { id: r }));
			});
		},
		showReview(e) {
			d = !1, T();
			let t = e.review.items[e.index], n = a?.expectedHead ?? i?.head;
			a = i && e.projectId === i.projectId ? {
				revision: t.candidate_revision,
				expectedHead: n,
				label: e.labels[e.index].candidate
			} : null, M(""), N();
		},
		dispose() {
			document.removeEventListener("visibilitychange", D), T(), c && URL.revokeObjectURL(c);
		},
		hostChanged(e) {
			m = e, S();
		}
	};
}
// mcp/app.js
function At(e) {
	let t = new AbortController(), n = (e) => document.getElementById(e), r = n("photo-stage"), i = n("wipe"), a = n("review-comment"), o = n("review-summary"), s = [n("baseline-photo"), n("candidate-photo")], c = new Intl.NumberFormat(void 0, { maximumFractionDigits: 2 }), l = (e, t, n) => Math.max(t, Math.min(n, e)), u = /* @__PURE__ */ new Set([
		"image/png",
		"image/jpeg",
		"image/webp"
	]), d = { state: "connecting" }, f, p, m = "pair", h = 1, g = !1, _ = .5, v = .5, y, b = !1, x, S = !1, C, T, E = 0, D, O = !1, k = !1, A = !1, j = !1, M = "";
	function N() {
		if (!C || typeof T != "string") return;
		let e = /^\/workflows\/([a-z0-9_]+)$/.exec(T);
		e && C.workflows.some((t) => t.uri === "quanta://workflows/" + e[1]) && (M = "quanta://workflows/" + e[1]);
	}
	function P() {
		return C?.workflows.find((e) => e.uri === M);
	}
	function F() {
		let t = P(), n = (t?.description ?? "").split(/(?<=\.)\s+(?=[A-Z])/);
		e("studio", {
			workflow: M,
			workflowDescription: n.shift() ?? "",
			workflowGuidance: n.join(" "),
			canUseWorkflow: !(A || !t || !X?.hasProject() && !d.canShareFeedback),
			workflowAction: X?.hasProject() ? "Use in editing brief" : d.shareMode === "send" ? "Send to chat" : "Add to chat draft"
		});
	}
	async function I() {
		if (!C?.file) return;
		if (O || k) {
			n("reload-brief").hidden = !1, n("brief-status").textContent = "The file may have changed. Your edits are still here.";
			return;
		}
		let e = ++E;
		try {
			let t = await Y.photo();
			if (e !== E) return;
			if (typeof t == "object") {
				if (O || k) return;
				n("studio-title").textContent = "Photo brief", n("brief-panel").hidden = !1, n("brief-text").value = t.text, D = t.version, n("brief-text").readOnly = !D, n("save-brief").disabled = !0, n("reload-brief").hidden = !0, n("brief-status").textContent = D ? "" : "Read-only file";
				return;
			}
			if (X.hasProject()) return;
			n("studio-photo").src = t, n("studio-photo").hidden = !1, z("photo-status", "");
		} catch (t) {
			e === E && z("photo-status", t.message);
		}
	}
	function ee(t) {
		C = t, f = void 0, e({
			screen: "studio",
			viewerLink: void 0,
			hasStudio: !0
		});
		let r = C.file;
		if (r) {
			let e = n("studio-photo");
			e.closest("div").dataset.file = "", e.alt = r.name, e.hidden = !0, n("studio-photo-name").textContent = r.name, n("open-original").hidden = !d.canOpenFile, I();
		}
		te(), e("studio", "workflows", C.workflows), C.workflows.some((e) => e.uri === M) || (M = C.workflows[0]?.uri ?? ""), N(), F(), ne(), X.showStudio(r);
	}
	function te() {
		e("studio", {
			reviews: C.reviews,
			visibleReviews: j ? C.reviews : C.reviews.slice(0, 4),
			allReviews: j
		});
	}
	function L() {
		j = !j, te(), j && n("studio-reviews").children[4]?.focus();
	}
	let R = !1;
	function ne() {
		if (R || !document.modelContext?.registerTool) return;
		let e = {
			name: "choose_photographic_workflow",
			description: "Select a photographic workflow in the open Quanta studio.",
			inputSchema: {
				type: "object",
				properties: { workflow: {
					type: "string",
					enum: C.workflows.map((e) => e.uri)
				} },
				required: ["workflow"]
			},
			async execute({ workflow: e }) {
				if (f || !C.workflows.some((t) => t.uri === e)) throw Error("This workflow is unavailable.");
				return M = e, F(), Y.workflowContext(P()), P().description;
			}
		};
		try {
			document.modelContext.registerTool(e), R = !0;
		} catch {}
	}
	async function re(t) {
		if (!A) {
			A = !0, e("studio", "busy", !0), z("studio-status", ""), F();
			try {
				await t();
			} catch (e) {
				z("studio-status", e.message || "Try again.");
			} finally {
				A = !1, e("studio", "busy", !1), F();
			}
		}
	}
	async function ie() {
		ee({
			...await Y.library(),
			file: C?.file
		});
	}
	n("open-original").onclick = () => re(() => Y.openOriginal()), n("brief-text").oninput = () => {
		O = !0, n("save-brief").disabled = !1, n("brief-status").textContent = "Unsaved changes";
	}, n("save-brief").onclick = async () => {
		if (k) return;
		k = !0;
		let e = n("brief-text");
		e.readOnly = !0, n("save-brief").disabled = !0;
		try {
			await Y.saveBrief(e.value, D), O = !1, n("brief-status").textContent = "Notes saved.", n("reload-brief").hidden = !0;
		} catch (e) {
			n("brief-status").textContent = e.message, n("reload-brief").hidden = !1;
		} finally {
			k = !1, e.readOnly = !1, n("save-brief").disabled = !O, O || await I();
		}
	}, n("reload-brief").onclick = () => {
		k || (O = !1, I());
	};
	function ae(e) {
		M = e, T = null, F(), P() && Y.workflowContext(P());
	}
	n("refresh-library").onclick = () => re(ie);
	let oe = () => re(async () => {
		f?.saving || (U(!1), await ie(), n("refresh-library").focus());
	}), se = () => re(async () => {
		X.hasProject() ? X.useWorkflow(P()) : (await Y.draftWorkflow(P(), C.file?.name.toLowerCase().endsWith(".quantabrief") ? n("brief-text").value : ""), z("studio-status", d.shareMode === "draft" ? "Workflow added to your chat draft." : "Workflow sent to chat."));
	});
	function z(e, t) {
		let r = n(e);
		r.textContent !== t && (r.textContent = t), r.hidden = !t;
	}
	function B() {
		return d.state === "ready" && !f?.expired;
	}
	function ce(e = {}) {
		if (Object.hasOwn(e, "openai/deepLink")) {
			let t = e["openai/deepLink"]?.url;
			t !== T && (T = t, N(), F());
		}
		for (let [t, n] of [
			["--color-background-primary", "--paper"],
			["--color-text-primary", "--ink"],
			["--color-text-secondary", "--muted"],
			["--color-border-primary", "--line"]
		]) {
			let r = e.styles?.variables?.[t];
			typeof r == "string" && CSS.supports("color", r) ? document.documentElement.style.setProperty(n, r) : document.documentElement.style.removeProperty(n);
		}
		let { theme: t, safeAreaInsets: n, displayMode: r } = e, i = document.documentElement;
		(t === "dark" || t === "light") && (i.dataset.theme = t), (r === "inline" || r === "fullscreen") && (r === "inline" && x === "fullscreen" && S && (S = !1, U(!1)), x = r, i.dataset.displayMode = r);
		for (let e of [
			"top",
			"right",
			"bottom",
			"left"
		]) {
			let t = n?.[e];
			Number.isFinite(t) && t >= 0 ? i.style.setProperty(`--safe-${e}`, `${t}px`) : i.style.removeProperty(`--safe-${e}`);
		}
	}
	function le(t) {
		if (t?.structuredContent?.studio) {
			ee(t.structuredContent);
			return;
		}
		let { review: n, project_id: r, project_name: i } = t?.structuredContent ?? {}, a = t?.isError ? null : yt(t?.structuredContent);
		if (e("viewerLink", a ?? void 0), t?.isError || typeof n?.id != "string" || typeof r != "string" || !Array.isArray(n.items) || !n.items.length || !n.items.every((e) => typeof e?.id == "string" && typeof e.baseline_revision == "string" && typeof e.candidate_revision == "string")) {
			e("connectionMessage", "This photo review could not be opened.");
			return;
		}
		m = {
			Wipe: "wipe",
			Baseline: "baseline",
			Revision: "candidate"
		}[t._meta?.["quanta/comparison"]] ?? "pair";
		let o = et(r, n.id);
		f = {
			review: n,
			projectId: r,
			key: o,
			link: a,
			index: 0,
			comments: /* @__PURE__ */ new Map(),
			...tt(o, n),
			cache: /* @__PURE__ */ new Map(),
			generation: 0
		};
		let s = t._meta?.["quanta/reviewLabels"];
		f.labels = n.items.map((e, t) => {
			let n = s?.[e.id];
			return {
				baseline: typeof n?.baseline == "string" && n.baseline.trim() ? n.baseline : e.baseline_revision.slice(0, 8),
				candidate: typeof n?.candidate == "string" && n.candidate.trim() ? n.candidate : `Revision ${t + 1}`
			};
		});
		let c = t._meta?.["quanta/reviewSubmission"];
		f.submissionKnown = c === null || de(f, c), e("review", {
			title: typeof n.title == "string" && n.title.trim() ? n.title : "Photo review",
			projectName: typeof i == "string" ? i : "",
			labels: f.labels.map(({ candidate: e }) => e),
			shareStatus: ""
		}), e("screen", "review"), V(), pe(f.index);
	}
	function V() {
		e("review", "notice", f.expired ? f.link ? "This in-chat review has expired. Continue in local Studio." : "This in-chat review has expired. Open the review again." : B() ? f.linkFailed ? "Open the Studio link again to try opening it directly." : "" : f.link ? "In-chat review is unavailable. Continue in local Studio." : "In-chat review is unavailable. Open the review again.");
	}
	function ue(t) {
		d = t, X?.hostChanged(t), F(), f ? (V(), J()) : (t.state === "read-only" || t.state === "closed") && e("connectionMessage", "In-chat photo review is unavailable.");
	}
	function de(e, t) {
		return t?.version !== 1 || t.project_id !== e.projectId || t.review_id !== e.review.id || !Array.isArray(t.comments) || t.comments.length !== e.review.items.length || !t.comments.every((t, n) => t?.item_id === e.review.items[n].id && typeof t.comment == "string") ? !1 : (e.submission = t, e.submissionKnown = !0, e.comments.clear(), rt(e.key), !0);
	}
	function fe() {
		f.draftError = !nt(f.key, f.review.items[f.index].id, f.comments);
	}
	function pe(t) {
		if (!f || f.saving || t < 0 || t >= f.review.items.length) return;
		f.index = t, X.showReview(f);
		let n = f.review.items[t], r = f.labels[t], a = f.pair?.itemId === n.id;
		w(() => {
			e("review", {
				index: t,
				position: `Revision ${t + 1} of ${f.review.items.length}`
			}), e("comparison", "a", {
				label: r.baseline,
				revision: n.baseline_revision
			}), e("comparison", "b", {
				label: r.candidate,
				revision: n.candidate_revision
			});
		}), !f.submission && B() && fe(), J(), a || (f.pair = void 0, i.value = "50", we(), xe(), ye(f, n));
	}
	function H(e, t) {
		let n = e?.structuredContent?.error, r = Error(typeof n?.message == "string" ? n.message : t);
		return r.code = n?.code, r.retryable = n?.retryable, r;
	}
	function me(t, { busy: n = !1, retry: r = !1 } = {}) {
		e("comparison", {
			message: t,
			busy: n,
			retry: r
		});
	}
	async function he(e) {
		if (e?.type !== "image" || typeof e.data != "string" || !u.has(e.mimeType)) throw Error("Quanta returned an unreadable preview.");
		let t = `data:${e.mimeType};base64,${e.data}`;
		try {
			let e = new Image();
			return e.src = t, await e.decode(), {
				url: t,
				width: e.naturalWidth,
				height: e.naturalHeight
			};
		} catch {
			throw Error("Quanta returned an unreadable preview.");
		}
	}
	async function ge(e, t) {
		let n = e.structuredContent;
		if (n?.item_id !== t) throw Error("Quanta returned a preview for another revision.");
		let r = e.content?.filter((e) => e.type === "image");
		if (r?.length !== 2) throw Error("Quanta did not return both previews.");
		let i = await Promise.all(r.map(he)), [a, o] = i;
		return {
			itemId: t,
			images: i,
			canWipe: n.can_wipe !== !1 && a.width === o.width && a.height === o.height
		};
	}
	function _e(e, t) {
		e.cache.set(t.itemId, t), e.cache.size > 4 && e.cache.delete(e.cache.keys().next().value);
	}
	function ve(e, t) {
		e.pair = t, m === "wipe" && !t.canWipe && (m = "pair"), me(""), xe();
	}
	async function ye(e, t) {
		let n = ++e.generation, r = () => e === f && e.generation === n, i = e.cache.get(t.id);
		if (i) e.cache.delete(t.id), _e(e, i), ve(e, i);
		else if (!B()) me("Preview unavailable in this chat.");
		else {
			me("Loading previews…", { busy: !0 });
			try {
				let n = await Y.loadPreview(t.id);
				if (e !== f) return;
				if (n.isError) throw H(n, "Quanta could not render these previews.");
				let i = n.structuredContent?.submission;
				if ((i === null || de(e, i)) && (e.submissionKnown = !0), J(), o.open && e.submission && !e.saving && Me(), !r()) return;
				let a = await ge(n, t.id);
				if (!r()) return;
				_e(e, a), ve(e, a);
			} catch (t) {
				if (!r()) return;
				t.code === "review_session_expired" && (e.expired = !0, e === f && V(), J()), me(t.message || "Quanta could not render these previews.", { retry: B() && t.retryable !== !1 });
			}
		}
	}
	function be() {
		let { pair: e } = f ?? {};
		if (!e) return "";
		if (r.hasAttribute("data-pannable")) return "Drag or use arrow keys to pan";
		if (!e.canWipe && m === "pair") return "Wipe requires matching frame geometry";
		let [t, n] = e.images.map(({ width: e, height: t }) => `${e} × ${t}`);
		return m === "baseline" ? `${t} preview` : m === "candidate" || t === n ? `${n} preview` : `A ${t} · B ${n}`;
	}
	function xe() {
		let t = f?.pair;
		w(() => {
			e("comparison", {
				mode: m,
				hasPair: !!t,
				canWipe: !!t?.canWipe
			}), e("comparison", "a", "url", t?.images[0].url), e("comparison", "b", "url", t?.images[1].url);
		}), K();
	}
	function U(t) {
		b = t, document.documentElement.toggleAttribute("data-inspecting", t), e("comparison", "inspecting", t);
	}
	function Se() {
		U(!b), b && x !== "fullscreen" && d.canExpand && !S ? (S = !0, Y.requestDisplayMode("fullscreen").then((e) => {
			e !== "fullscreen" && (S = !1), !b && e === "fullscreen" && S && Y.requestDisplayMode("inline").catch(() => {});
		}).catch(() => {
			S = !1;
		})) : !b && x === "fullscreen" && S && Y.requestDisplayMode("inline").catch(() => {});
	}
	function W(e, t, n) {
		return t <= e ? (e - t) / 2 : l(e / 2 - t * n, e - t, 0);
	}
	function Ce(e, t) {
		let n = f?.pair?.images[t], { clientWidth: r, clientHeight: i } = e.parentElement;
		if (!n || !r || !i) return null;
		let a = Math.min(r / n.width, i / n.height), o = window.devicePixelRatio || 1, s = 1 / o, c = g ? s : h * a, l = n.width * c, u = n.height * c, d = W(r, l, _), p = W(i, u, v);
		if (g) {
			let t = e.parentElement.getBoundingClientRect();
			d = Math.round((t.left + d) * o) / o - t.left, p = Math.round((t.top + p) * o) / o - t.top;
		}
		return {
			width: r,
			height: i,
			imageWidth: l,
			imageHeight: u,
			left: d,
			top: p,
			actualRelativeToFit: s / a
		};
	}
	function G(t) {
		let n = g ? t?.actualRelativeToFit : h, r = Math.max(4, t?.actualRelativeToFit ?? 1);
		e("comparison", "zoom", {
			canIn: !!(t && n < r),
			canOut: !!(t && n > 1),
			canFit: !(!t || !g && h === 1),
			canActual: !!t,
			actual: g,
			readout: t ? g ? "1:1" : `${c.format(h)}× fit` : "—"
		});
	}
	function K() {
		let t = s.map(Ce);
		for (let [e, n] of t.entries()) {
			if (!n) continue;
			let t = s[e].style;
			t.setProperty("--image-width", `${n.imageWidth}px`), t.setProperty("--image-height", `${n.imageHeight}px`), t.setProperty("--image-x", `${n.left}px`), t.setProperty("--image-y", `${n.top}px`);
		}
		r.toggleAttribute("data-pannable", t.some((e) => e && (e.imageWidth > e.width + 1 || e.imageHeight > e.height + 1))), e("comparison", "detail", be()), G(t[1] ?? t[0]);
		let n = t[0];
		if (m !== "wipe" || !n) {
			y = void 0;
			return;
		}
		let a = Math.max(0, n.left), o = Math.min(n.width, n.left + n.imageWidth) - a, c = Math.max(0, n.top), l = Math.min(n.height, n.top + n.imageHeight) - c;
		y = {
			left: a,
			width: o
		};
		let u = a + o * Number(i.value) / 100;
		r.style.setProperty("--wipe-x", `${u}px`), r.style.setProperty("--wipe-top", `${c}px`), r.style.setProperty("--wipe-height", `${l}px`), i.setAttribute("aria-valuetext", `${i.value}% baseline`);
	}
	function we() {
		h = 1, g = !1, _ = .5, v = .5;
	}
	function Te() {
		we(), xe();
	}
	function Ee() {
		f?.pair && !g && (g = !0, xe());
	}
	function De(e) {
		let t = q();
		if (!t) return;
		let n = g ? t.actualRelativeToFit : h, r = Math.max(4, t.actualRelativeToFit);
		if (e > 0 && n >= r || e < 0 && n <= 1) return;
		let i = l(n * 1.25 ** e, 1, r);
		i === 1 ? Te() : (h = i, g = !1, xe());
	}
	function q(e) {
		let t = (e?.target?.closest?.(".photo-pane"))?.classList.contains("baseline-pane") || m === "baseline" ? 0 : 1;
		return Ce(s[t], t);
	}
	function Oe(e, t, n) {
		if (e) {
			if (e.imageWidth > e.width) {
				let n = e.width / (2 * e.imageWidth);
				_ = l(t, n, 1 - n);
			}
			if (e.imageHeight > e.height) {
				let t = e.height / (2 * e.imageHeight);
				v = l(n, t, 1 - t);
			}
			K();
		}
	}
	function ke(e) {
		y && (i.value = String(l(Math.round((e - r.getBoundingClientRect().left - y.left) * 100 / y.width), 0, 100)), K());
	}
	function Ae(e) {
		e !== m && (m = e, xe());
	}
	document.addEventListener("keydown", (e) => {
		e.key !== "Escape" || e.defaultPrevented || !b || o.open || (e.preventDefault(), Se(), n("inspect").focus());
	}, { signal: t.signal }), i.addEventListener("input", K), r.addEventListener("click", (e) => {
		m === "wipe" && !r.hasAttribute("data-pannable") && e.target.closest(".photo-window") && ke(e.clientX);
	});
	let je = new ResizeObserver(K);
	je.observe(r), window.addEventListener("resize", K, { signal: t.signal }), r.addEventListener("pointerdown", (e) => {
		if (!(p || e.button !== 0)) {
			if (e.target.closest("#wipe-widget")) e.preventDefault(), i.focus({ preventScroll: !0 }), p = {
				id: e.pointerId,
				type: "wipe"
			}, ke(e.clientX);
			else {
				if (!r.hasAttribute("data-pannable") || !e.target.closest(".photo-window")) return;
				let t = q(e);
				if (!t) return;
				r.focus({ preventScroll: !0 });
				let n = (t.width / 2 - t.left) / t.imageWidth, i = (t.height / 2 - t.top) / t.imageHeight;
				p = {
					id: e.pointerId,
					type: "pan",
					box: t,
					startX: n,
					startY: i,
					x: e.clientX,
					y: e.clientY
				}, r.toggleAttribute("data-dragging", !0);
			}
			r.setPointerCapture(e.pointerId);
		}
	}), r.addEventListener("pointermove", (e) => {
		if (p?.id !== e.pointerId) return;
		if (p.type === "wipe") {
			ke(e.clientX);
			return;
		}
		let { box: t, startX: n, startY: r, x: i, y: a } = p;
		Oe(t, n - (e.clientX - i) / t.imageWidth, r - (e.clientY - a) / t.imageHeight);
	}), r.addEventListener("lostpointercapture", (e) => {
		p?.id === e.pointerId && (p = void 0, r.removeAttribute("data-dragging"));
	}), r.addEventListener("dblclick", (e) => {
		e.target.closest(".photo-window") && (g ? Te() : Ee());
	}), r.addEventListener("keydown", (e) => {
		if (e.target !== r || e.altKey || e.ctrlKey || e.metaKey) return;
		let t = {
			"+": () => De(1),
			"=": () => De(1),
			"-": () => De(-1),
			0: Te,
			1: Ee
		}[e.key];
		if (t) {
			e.preventDefault(), t();
			return;
		}
		let n = {
			ArrowLeft: [-1, 0],
			ArrowRight: [1, 0],
			ArrowUp: [0, -1],
			ArrowDown: [0, 1]
		}[e.key];
		if (!n || !r.hasAttribute("data-pannable")) return;
		let i = q();
		i && (e.preventDefault(), Oe(i, _ + n[0] * 36 / i.imageWidth, v + n[1] * 36 / i.imageHeight));
	});
	function J() {
		let { index: t, review: n, comments: r, submission: i, submissionKnown: a, saving: o, draftError: s } = f, c = !!i, l = r.get(n.items[t].id) ?? "", u = n.items.findIndex(({ id: e }) => $e(r.get(e) ?? "") > Ye), p = B() && !c, m = u === t || $e(l) > 4096, h = m ? "Shorten this comment before submitting. The limit is 4 KB of text." : u >= 0 ? `Shorten the comment on revision ${u + 1} before submitting.` : "";
		e("review", {
			submitted: c,
			saving: !!o,
			status: c ? "Submitted" : o ? "Submitting…" : "",
			canEdit: p && !o,
			invalid: m,
			comment: l,
			recordedComment: i?.comments[t].comment || "No comment on this revision.",
			draftStatus: c ? at(i) : r.size ? s ? "Draft is available until you close this tab." : "Draft saved on this device" : "",
			error: h,
			canSubmit: !o && (c || B() && a && u < 0),
			canShare: c && !!d.canShareFeedback,
			shareDisabled: !!(f.sharing || f.shared),
			shareLabel: d.shareMode === "draft" ? "Add to chat draft" : "Send to chat"
		});
	}
	function Me() {
		let { review: t, labels: n, submission: r, comments: i, saving: a, submitError: o } = f;
		e("summary", {
			title: r ? "Submitted feedback" : "Review your feedback",
			description: r ? at(r) : "Feedback is saved to this review. Once submitted, it can’t be edited.",
			entries: t.items.map(({ id: e }, t) => ({
				label: `${t + 1}. ${n[t].candidate}`,
				comment: r?.comments[t].comment ?? i.get(e)
			})),
			submitted: !!r,
			saving: !!a,
			canSubmit: !a && B(),
			error: o || ""
		});
	}
	function Ne(e) {
		if (!f || f.submission || f.saving) return;
		let { id: t } = f.review.items[f.index];
		e ? f.comments.set(t, Qe(e)) : f.comments.delete(t), fe(), J();
	}
	function Pe() {
		f && (f.submitError = "", Me(), o.showModal());
	}
	async function Fe() {
		let e = f;
		if (e && !e.saving && !e.submission && B()) {
			e.saving = !0, e.submitError = "", J(), Me();
			try {
				let t = await Y.submit(it(e.review, e.comments));
				if (t.isError) throw H(t, "Quanta could not save this feedback.");
				if (!de(e, t.structuredContent?.submission)) throw Error("Quanta did not confirm that feedback was saved. Try submitting again.");
			} catch (t) {
				e.submitError = t.message || "Quanta could not save this feedback.", t.code === "review_session_expired" && (e.expired = !0, e === f && V());
			} finally {
				e.saving = !1, e === f && Ie(e);
			}
		}
	}
	function Ie(t) {
		J(), t.submission ? (o.open && o.close(), n("review-feedback-heading").focus({ preventScroll: !0 })) : o.open ? Me() : e("review", "error", t.submitError);
	}
	async function Le() {
		let t = f;
		if (!(!t?.submission || t.sharing || t.shared)) {
			t.sharing = !0, J(), e("review", "shareStatus", "");
			try {
				await Y.shareFeedback(t.submission), t.shared = !0, t === f && e("review", "shareStatus", d.shareMode === "draft" ? "Added to your chat draft." : "Sent to chat.");
			} catch (n) {
				t === f && e("review", "shareStatus", n.message || "The chat host could not receive feedback.");
			} finally {
				t.sharing = !1, t === f && J();
			}
		}
	}
	function Re(e) {
		let t = f;
		!t?.link || !d.canOpenLink || t.linkFailed || e.button !== 0 || e.altKey || e.ctrlKey || e.metaKey || e.shiftKey || (e.preventDefault(), Y.openViewer(t.link).catch(() => {
			t.linkFailed = !0, t === f && V();
		}));
	}
	let Y = Ct({
		onToolResult: le,
		onResourceUpdated: I,
		onHostContext: ce,
		onStatus: ue,
		onToolCancelled: () => e("connectionMessage", "The photo review was cancelled.")
	}), X = kt(Y, {
		backToStudio: () => re(ie),
		onProjectChange: F,
		setView: e
	});
	return {
		actions: {
			select: pe,
			changeComment: Ne,
			openSummary: Pe,
			submit: Fe,
			share: Le,
			openViewer: Re,
			comparison: {
				changeMode: Ae,
				inspect: Se,
				zoom: De,
				fit: Te,
				actual: Ee,
				retry: () => {
					f && ye(f, f.review.items[f.index]);
				}
			},
			closeSummary: () => o.close(),
			editComment: (e) => {
				o.close(), pe(e), a.focus({ preventScroll: !0 });
			},
			backToStudio: oe,
			selectWorkflow: ae,
			useWorkflow: se,
			toggleReviews: L,
			project: X.actions,
			resumeReview: (e) => re(() => Y.resume(e.project, e.id))
		},
		dispose() {
			t.abort(), je.disconnect(), f = void 0, E++, X.dispose(), Y.stop();
		}
	};
}
// node_modules/solid-js/store/dist/store.js
var jt = Symbol("store-raw"), Mt = Symbol("store-node"), $ = Symbol("store-has"), Nt = Symbol("store-self");
function Pt(e) {
	let t = e[i];
	if (!t && (Object.defineProperty(e, i, { value: t = new Proxy(e, Ht) }), !Array.isArray(e))) {
		let n = Object.keys(e), r = Object.getOwnPropertyDescriptors(e), i = Object.getPrototypeOf(e), a = i !== null && typeof e == "object" && !!e && !Array.isArray(e) && i !== Object.prototype;
		if (a) {
			let e = Object.getOwnPropertyDescriptors(i);
			n.push(...Object.keys(e)), Object.assign(r, e);
		}
		for (let i = 0, o = n.length; i < o; i++) {
			let o = n[i];
			a && o === "constructor" || r[o].get && Object.defineProperty(e, o, {
				configurable: !0,
				enumerable: r[o].enumerable,
				get: r[o].get.bind(t)
			});
		}
	}
	return t;
}
function Ft(e) {
	let t;
	return typeof e == "object" && !!e && (e[i] || !(t = Object.getPrototypeOf(e)) || t === Object.prototype || Array.isArray(e));
}
function It(e, t = /* @__PURE__ */ new Set()) {
	let n, r, i, a;
	if (n = e != null && e[jt]) return n;
	if (!Ft(e) || t.has(e)) return e;
	if (Array.isArray(e)) {
		Object.isFrozen(e) ? e = e.slice(0) : t.add(e);
		for (let n = 0, a = e.length; n < a; n++) i = e[n], (r = It(i, t)) !== i && (e[n] = r);
	} else {
		Object.isFrozen(e) ? e = Object.assign({}, e) : t.add(e);
		let n = Object.keys(e), o = Object.getOwnPropertyDescriptors(e);
		for (let s = 0, c = n.length; s < c; s++) a = n[s], o[a].get || (i = e[a], (r = It(i, t)) !== i && (e[a] = r));
	}
	return e;
}
function Lt(e, t) {
	let n = e[t];
	return n || Object.defineProperty(e, t, { value: n = Object.create(null) }), n;
}
function Rt(e, t, n) {
	if (e[t]) return e[t];
	let [r, i] = b(n, {
		equals: !1,
		internal: !0
	});
	return r.$ = i, e[t] = r;
}
function zt(e, t) {
	let n = Reflect.getOwnPropertyDescriptor(e, t);
	return !n || n.get || !n.configurable || t === i || t === Mt || (delete n.value, delete n.writable, n.get = () => e[i][t]), n;
}
function Bt(e) {
	O() && Rt(Lt(e, Mt), Nt)();
}
function Vt(e) {
	return Bt(e), Reflect.ownKeys(e);
}
var Ht = {
	get(e, t, n) {
		if (t === jt) return e;
		if (t === i) return n;
		if (t === a) return Bt(e), n;
		let r = Lt(e, Mt), o = r[t], s = o ? o() : e[t];
		if (t === Mt || t === $ || t === "__proto__") return s;
		if (!o) {
			let n = Object.getOwnPropertyDescriptor(e, t);
			O() && (typeof s != "function" || Object.prototype.hasOwnProperty.call(e, t)) && !(n && n.get) && (s = Rt(r, t, s)());
		}
		return Ft(s) ? Pt(s) : s;
	},
	has(e, t) {
		return t === jt || t === i || t === a || t === Mt || t === $ || t === "__proto__" || (O() && Rt(Lt(e, $), t)(), t in e);
	},
	set() {
		return !0;
	},
	deleteProperty() {
		return !0;
	},
	ownKeys: Vt,
	getOwnPropertyDescriptor: zt
};
function Ut(e, t, n, r = !1) {
	if (t === "__proto__" || !r && e[t] === n) return;
	let i = e[t], a = e.length;
	n === void 0 ? (delete e[t], e[$] && e[$][t] && i !== void 0 && e[$][t].$()) : (e[t] = n, e[$] && e[$][t] && i === void 0 && e[$][t].$());
	let o = Lt(e, Mt), s;
	if ((s = Rt(o, t, i)) && s.$(() => n), Array.isArray(e) && e.length !== a) {
		for (let t = e.length; t < a; t++) (s = o[t]) && s.$();
		(s = Rt(o, "length", a)) && s.$(e.length);
	}
	(s = o[Nt]) && s.$();
}
function Wt(e, t) {
	let n = Object.keys(t);
	for (let r = 0; r < n.length; r += 1) {
		let i = n[r];
		Gt(i) || Ut(e, i, t[i]);
	}
}
function Gt(e) {
	return e === "__proto__" || e === "constructor" || e === "prototype";
}
function Kt(e, t) {
	if (typeof t == "function" && (t = t(e)), t = It(t), Array.isArray(t)) {
		if (e === t) return;
		let n = 0, r = t.length;
		for (; n < r; n++) {
			let r = t[n];
			e[n] !== r && Ut(e, n, r);
		}
		Ut(e, "length", r);
	} else Wt(e, t);
}
function qt(e, t, n = []) {
	let r, i = e;
	if (t.length > 1) {
		r = t.shift();
		let a = typeof r, o = Array.isArray(e);
		if (a === "string" && (r === "__proto__" || t.length > 1 && Gt(r))) return;
		if (Array.isArray(r)) {
			for (let i = 0; i < r.length; i++) qt(e, [r[i]].concat(t), n);
			return;
		}
		if (o && a === "function") {
			for (let i = 0; i < e.length; i++) r(e[i], i) && qt(e, [i].concat(t), n);
			return;
		}
		if (o && a === "object") {
			let { from: i = 0, to: a = e.length - 1, by: o = 1 } = r;
			for (let r = i; r <= a; r += o) qt(e, [r].concat(t), n);
			return;
		}
		if (t.length > 1) {
			qt(e[r], t, [r].concat(n));
			return;
		}
		i = e[r], n = [r].concat(n);
	}
	let a = t[0];
	typeof a == "function" && (a = a(i, n), a === i) || (r !== void 0 || a != null) && (a = It(a), r === void 0 || Ft(i) && Ft(a) && !Array.isArray(a) ? Wt(i, a) : Ut(e, r, a));
}
function Jt(...[e, t]) {
	let n = It(e || {}), r = Array.isArray(n), i = Pt(n);
	function a(...e) {
		w(() => {
			r && e.length === 1 ? Kt(n, e[0]) : qt(n, e);
		});
	}
	return [i, a];
}
// mcp/view-state.ts
function Yt() {
	return Jt({
		screen: "connecting",
		connectionMessage: "Waiting for a photo review…",
		viewerLink: void 0,
		hasStudio: !1,
		studio: {
			busy: !1,
			allReviews: !1,
			reviews: [],
			visibleReviews: [],
			workflow: "",
			workflows: [],
			workflowDescription: "",
			workflowGuidance: "",
			workflowAction: "Add to chat draft",
			canUseWorkflow: !1
		},
		review: {
			title: "",
			projectName: "",
			position: "",
			index: 0,
			labels: [],
			notice: "",
			status: "",
			error: "",
			comment: "",
			draftStatus: "",
			recordedComment: "",
			submitted: !1,
			saving: !1,
			canEdit: !1,
			canSubmit: !1,
			invalid: !1,
			canShare: !1,
			shareDisabled: !1,
			shareLabel: "Send to chat",
			shareStatus: ""
		},
		project: {
			reviews: [],
			decision: {
				active: !1,
				saved: !1,
				busy: !1,
				description: "",
				status: ""
			}
		},
		comparison: {
			mode: "pair",
			a: { label: "" },
			b: { label: "" },
			hasPair: !1,
			canWipe: !1,
			inspecting: !1,
			message: "",
			retry: !1,
			busy: !1,
			detail: "",
			zoom: {
				readout: "—",
				canIn: !1,
				canOut: !1,
				canFit: !1,
				canActual: !1,
				actual: !1
			}
		},
		summary: {
			title: "Review your feedback",
			description: "",
			entries: [],
			submitted: !1,
			saving: !1,
			canSubmit: !1,
			error: ""
		}
	});
}
// mcp/main.tsx
var Xt = /*#__PURE__*/ U("<main class=review-app><header class=masthead><div class=brand><span class=brand-wordmark role=img aria-label=Quanta></span><span class=brand-product></span></div><a id=open-viewer class=viewer-link target=_blank rel=\"noopener noreferrer\">Open in Studio <span class=external-icon aria-hidden=true></span></a></header><section id=connection class=connection role=status><p id=connection-message></p></section><p id=studio-status role=status hidden></p><button id=studio-back type=button>‹ Back to studio");
function Zt(e) {
	let [t, n] = Yt(), r, i = () => r.actions;
	return E(() => {
		r = At(n), D(r.dispose);
	}), [(() => {
		var n = Xt(), r = n.firstChild, a = r.firstChild, o = a.firstChild.nextSibling, s = a.nextSibling, c = r.nextSibling, l = c.firstChild, u = c.nextSibling, d = u.nextSibling;
		return G(o, () => t.screen === "studio" ? "Studio" : "Photo Review"), s.$$click = (e) => i().openViewer(e), G(l, () => t.connectionMessage), G(n, H(Je, {
			get examplePhoto() {
				return e.examplePhoto;
			},
			get active() {
				return t.screen === "studio";
			},
			get view() {
				return t.studio;
			},
			get project() {
				return t.project;
			},
			actions: i
		}), u), d.$$click = () => i().backToStudio(), G(n, H(He, {
			get active() {
				return t.screen === "review";
			},
			get view() {
				return t.review;
			},
			get comparison() {
				return t.comparison;
			},
			actions: i
		}), null), G(n, H(Ne, {
			get view() {
				return t.project.decision;
			},
			actions: () => i().project
		}), null), G(n, H(Pe, {}), null), x((e) => {
			var n = t.viewerLink, r = !t.viewerLink, i = t.screen !== "connecting", a = t.screen !== "review" || !t.hasStudio;
			return n !== e.e && W(s, "href", e.e = n), r !== e.t && (s.hidden = e.t = r), i !== e.a && (c.hidden = e.a = i), a !== e.o && (d.hidden = e.o = a), e;
		}, {
			e: void 0,
			t: void 0,
			a: void 0,
			o: void 0
		}), n;
	})(), H(Fe, {
		get view() {
			return t.summary;
		},
		actions: i
	})];
}
var Qt = document.querySelector("#app");
Qt && xe(() => H(Zt, { get examplePhoto() {
	return Qt.dataset.examplePhoto ?? "";
} }), Qt), Se(["click"]);
export { Zt as ReviewApp };
