"""The layer-local fit for word-table model 1b (Bob specs/word-table-train.md, Model 1b, section 2): numpy only.

Each observation is one token at one PLE layer l: a target r (what the student's stream should gain at layer l to
match the teacher's), and the freed rows its Latin n-gram window hashes to, one per ple2 head. As Lamplight 0331 builds
it, the heads' rows are laid side by side (not summed) and one projection per layer maps them to the stream:

  r ~ P_l [x_1; x_2; ...; x_H]  =  sum over heads h of P_l,h x_h      (P_l is hidden x width*H)

Fitting alternates two ridge solves, as the recipe says:

  rows:  each row x (of head h) from its own normal equations, the other rows held at their last value (Jacobi):
         (sum_l c_xl P_lh'P_lh + row_ridge I) x = sum over its observations of P_lh'(r - P_l s_old) + P_lh'P_lh x_old
  proj:  each P_l = (sum r s')(sum s s' + proj_ridge I)^-1, with s = the token's rows side by side

The observations come from `chunks()`, a callable that yields (layer, r [T, D], rows [T, H]) blocks again on every pass
(the caller streams them from the activation dumps). Row ids are this fit's own compact ids (0..n-1, `grow` adds more as
new rows are seen); -1 marks a head that adds nothing for that token (a window that isn't all Latin). Each row belongs
to one head (`head`). The caller maps table rows to these ids and back, so this file knows nothing of the GGUF.
"""
import numpy as np


class Ple2Fit:
    def __init__(self, width, heads, layers, hidden, row_ridge=1e-2, proj_ridge=1e-3, seed=0):
        self.d, self.H, self.D = width, heads, hidden
        self.layers = list(layers)
        self.li = {l: i for i, l in enumerate(self.layers)}
        self.row_ridge, self.proj_ridge = row_ridge, proj_ridge
        rng = np.random.default_rng(seed)
        self.rows = np.zeros((0, width), np.float32)
        self.head = np.zeros(0, np.int8)
        self.prior = None  # rows from an earlier block: the row ridge then pulls toward them, not toward 0
        self.proj = {}
        k = width * heads
        for l in self.layers:  # a random orthogonal start, scaled 0.02 (orthonormal columns, or rows if hidden < k)
            if hidden >= k:
                q, _ = np.linalg.qr(rng.standard_normal((hidden, k)))
            else:
                q = np.linalg.qr(rng.standard_normal((k, hidden)))[0].T
            self.proj[l] = (0.02 * q).astype(np.float32)

    @property
    def n(self):
        return self.rows.shape[0]

    def grow(self, heads):
        """Adds rows (at zero) for the given heads; answers their ids."""
        heads = np.asarray(heads, np.int8)
        start = self.n
        self.rows = np.concatenate([self.rows, np.zeros((len(heads), self.d), np.float32)])
        self.head = np.concatenate([self.head, heads])
        return np.arange(start, start + len(heads))

    def side(self, rows):
        """s for each token: its heads' rows side by side ([T, H] ids -> [T, H*d])."""
        ok = rows >= 0
        x = self.rows[np.where(ok, rows, 0)] * ok[..., None]
        return x.reshape(rows.shape[0], self.H * self.d)

    def _blk(self, P, h):
        return P[:, h * self.d:(h + 1) * self.d]

    def fit_rows(self, chunks):
        c = np.zeros((self.n, len(self.layers)), np.float32)
        b = np.zeros((self.n, self.d), np.float64)
        for l, r, rows in chunks():
            if self.n > c.shape[0]:  # the caller grew rows while reading this pass
                c = np.concatenate([c, np.zeros((self.n - c.shape[0], c.shape[1]), np.float32)])
                b = np.concatenate([b, np.zeros((self.n - b.shape[0], self.d))])
            P = self.proj[l]
            e = r - self.side(rows) @ P.T
            for h in range(self.H):
                ids = rows[:, h]
                ok = ids >= 0
                if not ok.any():
                    continue
                Ph = self._blk(P, h)
                idx = ids[ok]
                np.add.at(b, idx, e[ok] @ Ph + self.rows[idx] @ (Ph.T @ Ph))
                np.add.at(c[:, self.li[l]], idx, 1.0)
        seen = np.nonzero(c.sum(1) > 0)[0]
        eye = np.eye(self.d) * self.row_ridge
        for h in range(self.H):
            Gs = np.stack([self._blk(self.proj[l], h).T @ self._blk(self.proj[l], h) for l in self.layers]).astype(np.float64)
            mine = seen[self.head[seen] == h]
            for i in range(0, len(mine), 4096):
                ids = mine[i:i + 4096]
                A = np.einsum("fl,lij->fij", c[ids].astype(np.float64), Gs) + eye
                rhs = b[ids]
                if self.prior is not None:
                    old = ids[ids < len(self.prior)]
                    rhs[: len(old)] += self.row_ridge * self.prior[old]  # ids are sorted, so the old ones come first
                self.rows[ids] = np.linalg.solve(A, rhs[..., None])[..., 0].astype(np.float32)
        return len(seen)

    def fit_proj(self, chunks):
        """Solves the projection of every layer the pass had data for; the others keep theirs."""
        k = self.H * self.d
        S = {l: np.zeros((k, k)) for l in self.layers}
        R = {l: np.zeros((self.D, k)) for l in self.layers}
        seen = set()
        for l, r, rows in chunks():
            seen.add(l)
            s = self.side(rows).astype(np.float64)
            S[l] += s.T @ s
            R[l] += r.astype(np.float64).T @ s
        eye = np.eye(k) * self.proj_ridge
        for l in seen:
            self.proj[l] = np.linalg.solve((S[l] + eye).T, R[l].T).T.astype(np.float32)

    def loss(self, chunks):
        """Mean squared residual left per observation, and with nothing fitted (the student as it is)."""
        left = base = n = 0.0
        for l, r, rows in chunks():
            e = r - self.side(rows) @ self.proj[l].T
            left += float((e.astype(np.float64) ** 2).sum())
            base += float((r.astype(np.float64) ** 2).sum())
            n += r.shape[0]
        return left / max(1, n), base / max(1, n)

    def fit(self, chunks, rounds=3, said=None, measure=True):
        """measure=False skips the loss pass but on the last round (each pass reads the dumps again when uncached)."""
        hist = []
        for k in range(rounds):
            used = self.fit_rows(chunks)
            self.fit_proj(chunks)
            left, base = self.loss(chunks) if measure or k == rounds - 1 else (None, None)
            hist.append({"round": k + 1, "rows": used, "left": left, "base": base})
            if said:
                said(k + 1, used, left, base)
        return hist
