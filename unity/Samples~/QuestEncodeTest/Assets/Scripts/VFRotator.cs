using UnityEngine;

// Moves and turns the test cubes so the clip and photo show motion and color.
public class VFRotator : MonoBehaviour
{
    public Vector3 axis = Vector3.up;
    public float degreesPerSecond = 90f;
    public Vector3 moveAxis = Vector3.up;
    public float moveRange = 0.25f;
    public float moveSpeed = 1.2f;

    Vector3 startPos;

    void Start()
    {
        startPos = transform.localPosition;
    }

    void Update()
    {
        transform.Rotate(axis, degreesPerSecond * Time.deltaTime, Space.World);
        transform.localPosition = startPos + moveAxis * (Mathf.Sin(Time.time * moveSpeed) * moveRange);
    }
}
