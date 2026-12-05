"""CPU oracle for Penumbra's categorical C/d/F wavelength ownership.

The three Fraunhofer samples are not a spectral integration of the image.
A path uses precisely one band for both its one-hot RGB estimator and every
wavelength-sensitive interface; leaf layout and tile order cannot change it.
"""
from dataclasses import dataclass
from math import isfinite

_MASK=(1<<32)-1
C_D_F_NM=(656.2725,587.5618,486.1327)


def hash32(v):
    a=((v^(v>>16))*0x7feb352d)&_MASK
    b=((a^(a>>15))*0x846ca68b)&_MASK
    return b^(b>>16)


def categorical_band(global_sample, seed, ordinal):
    if any(type(x) is not int or not 0<=x<=_MASK for x in (global_sample,seed,ordinal)):
        raise ValueError("invalid wavefront counter")
    return (hash32(global_sample^seed^0x4f505449)%3+ordinal%3)%3


@dataclass(frozen=True)
class Window:
    film_width:int
    film_height:int
    x:int
    y:int
    tile_width:int
    tile_height:int

    def global_index(self,i):
        w,h,x,y,tw,th=self.film_width,self.film_height,self.x,self.y,self.tile_width,self.tile_height
        if not (all(type(v) is int for v in (w,h,x,y,tw,th,i)) and
                0<w*h<=1<<32 and min(w,h,tw,th)>0 and x>=0 and y>=0 and
                x+tw<=w and y+th<=h and 0<=i<tw*th):
            raise ValueError("invalid sampled raster window")
        return (y+i//tw)*w+x+i%tw


@dataclass(frozen=True)
class PathBand:
    index:int

    def __post_init__(self):
        if type(self.index) is not int or not 0<=self.index<3:
            raise ValueError("invalid latched band")

    @property
    def spectral_nm(self):
        return C_D_F_NM[self.index]

    def weight(self):
        return tuple(3 if i==self.index else 0 for i in range(3))

    def incident_or_transmitted_ior(self, indices):
        if len(indices)!=3 or not all(isfinite(x) and 1<=x<=10 for x in indices):
            raise ValueError("invalid C/d/F optical table")
        return indices[self.index]


def latch_path(window,local_i,seed,ordinal):
    return PathBand(categorical_band(window.global_index(local_i),seed,ordinal))


def audit_legacy_mapping(window,seed,ordinal):
    """Model the pre-fix combination primary global / shade local for diagnosis."""
    return sum(latch_path(window,i,seed,ordinal).index!=categorical_band(i,seed,ordinal)
               for i in range(window.tile_width*window.tile_height))
