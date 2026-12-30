import math, sys
# A nautilus-like shell, as a mesh to look at.
n, m = 420, 72
v, f = [], []
for i in range(n + 1):
    a = i / n * 3.1 * 2 * math.pi
    g = math.exp(0.155 * a)
    r = 0.052 * g * (1 + 0.035 * math.sin(a * 11))
    cx, cy, cz = 0.075 * g * math.cos(a), 0.075 * g * math.sin(a), 0.0
    for j in range(m):
        t = j / m * 2 * math.pi
        rr = r * (1 + 0.012 * math.cos(9 * t))
        d = math.cos(t) * rr
        v.append((cx + d * math.cos(a), cy + d * math.sin(a), cz + math.sin(t) * rr * 1.25))
for i in range(n):
    for j in range(m):
        k = (j + 1) % m
        f.append((i * m + j + 1, (i + 1) * m + j + 1, (i + 1) * m + k + 1, i * m + k + 1))
v.append((v[0][0], v[0][1], 0)); c0 = len(v)
for j in range(m): f.append((c0, j + 1, (j + 1) % m + 1))
e = n * m
cx = sum(p[0] for p in v[e:e + m]) / m; cy = sum(p[1] for p in v[e:e + m]) / m
v.append((cx, cy, 0)); c1 = len(v)
for j in range(m): f.append((c1, e + (j + 1) % m + 1, e + j + 1))
with open(sys.argv[1], 'w') as o:
    for p in v: o.write('v %.5f %.5f %.5f\n' % p)
    for q in f: o.write('f ' + ' '.join(map(str, q)) + '\n')
