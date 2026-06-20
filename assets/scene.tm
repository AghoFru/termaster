{
  "groups": [
    {
      "transform": {
        "SpinTranslateY": {
          "spin_angle": 0.0,
          "spin_angle_per_tick": -0.034906585,
          "offset": {
            "x": 0.0,
            "y": 0.0,
            "z": 0.0
          },
          "velocity_per_tick": {
            "x": 0.0,
            "y": 0.0,
            "z": 0.0
          }
        }
      },
      "objects": [
        {
          "shape": "Mesh",
          "path": "assets/magnolia.obj",
          "center": {
            "x": 0.0,
            "y": 0.25,
            "z": 2.0
          },
          "scale": 2.0,
          "triangle_render_mode": "Fill"
        }
      ]
    }
  ],
  "lights": [
    {
      "light": "Directional",
      "direction": {
        "x": -0.25,
        "y": -0.65,
        "z": -0.75
      },
      "intensity": 0.55
    },
    {
      "light": "Point",
      "position": {
        "x": 0.0,
        "y": 1.25,
        "z": 1.15
      },
      "intensity": 0.9,
      "radius": 4.0
    },
    {
      "light": "Spot",
      "position": {
        "x": -1.4,
        "y": 1.2,
        "z": 1.4
      },
      "direction": {
        "x": 1.0,
        "y": -0.65,
        "z": 0.35
      },
      "intensity": 0.35,
      "radius": 5.0,
      "inner_angle": 0.31415927,
      "outer_angle": 0.7853982
    }
  ],
  "caption": "get well soon"
}