"""Independent volume references in mm^3. No SolidCraft import."""
import json
from pathlib import Path
import math as M

def torus(R, r, A):
    return 2 * M.pi**2 * R * (r*r + A*A/2)

def sphere(R, A, k):
    D = M.prod(2*j/(2*j+1) for j in range(1, k+1))
    return 4*M.pi*R**3/3 + 2*M.pi*R*A*A*D

# Integrate the swept radial volume with an independent periodic grid.
def tube_integral(R, r, A, n, m, phase, N=101):
    step = M.tau/N
    def term(i, j):
        v = j*step
        q = r + A*M.cos(n*i*step + m*v + phase)
        return R*q*q/2 + M.cos(v)*q**3/3
    return step**2 * M.fsum(term(i, j) for i in range(N) for j in range(N))

# dOmega = du dz for unit-sphere height z. Use Simpson in z.
def radial_integral(R, A, k, phase, N=1024, L=61):
    def row(j):
        z = 2*j/N - 1
        a = A * (1-z*z)**(k/2)
        weight = 1 if j in (0, N) else (4 if j % 2 else 2)
        return weight * M.fsum((R+a*M.cos(k*i*M.tau/L+phase))**3
                               for i in range(L))
    return M.fsum(row(j) for j in range(N+1)) * (2/N)/3 * (M.tau/L)/3

def latitude_volume(R, A, k, phase, elevation, bands, steps=4096):
    """Integrate the azimuth average of r cubed over unit height."""
    def row(i):
        z = 2*i/steps - 1
        base = R + elevation*(1-z*z)*M.cos(2*bands*M.asin(z))
        weight = 1 if i in (0, steps) else (4 if i % 2 else 2)
        return weight*(base**3 + 1.5*base*A*A*(1-z*z)**k)
    return M.tau*2*M.fsum(row(i) for i in range(steps+1))/(9*steps)


def reference(name, p):
    if name == "S4":
        return latitude_volume(*p)
    return (torus if name.startswith("T") else sphere)(*p[:3])


def compare(label, reference, integral):
    if not M.isclose(reference, integral, rel_tol=1e-10, abs_tol=1e-7):
        raise ValueError((label, reference, integral))
    print(f"{label}  {reference:.6f}  integral={integral:.6f}")

if __name__ == "__main__":
    cases = json.loads(Path(__file__).with_name("cases.json").read_text())
    for name, p in cases.items():
        if name.startswith("T"):
            compare(name, torus(*p[:3]), tube_integral(*p))
        elif name == "S4":
            compare(name, latitude_volume(*p), latitude_volume(*p, steps=8192))
        else:
            compare(name, sphere(*p[:3]), radial_integral(*p))
