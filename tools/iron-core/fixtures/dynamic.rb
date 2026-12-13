def dynamic(nums)
  nums.public_send(:sum)
end
